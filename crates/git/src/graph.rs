//! Virtualized commit graph metro-lane layout engine.
//!
//! Computes deterministic branch/merge lane assignments and color indices in linear time
//! per active lane so virtualized UI lists can render 100k+ commit histories without
//! blocking the frame budget.

use serde::{Deserialize, Serialize};

/// Input commit node in topological order (newest commit first, parents following).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitNode {
    /// Full or abbreviated Git commit OID.
    pub hash: String,
    /// Ordered parent commit hashes (first parent at index 0; additional parents are merges).
    pub parents: Vec<String>,
}

/// Visual role of a metro-lane segment connecting adjacent graph rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SegmentKind {
    /// Unrelated branch passing straight through this row without touching the commit node.
    Straight,
    /// Primary lineage edge from the commit node to its first parent lane.
    CommitToParent,
    /// Merge edge branching from the commit node out to a secondary parent lane.
    MergeIn,
    /// Duplicate active lane converging into the commit's primary column.
    BranchCollapse,
}

/// A single line or curve segment rendered on a [`GraphRow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LaneSegment {
    /// Source column index (0-based from left).
    pub from_col: usize,
    /// Destination column index (0-based from left).
    pub to_col: usize,
    /// Deterministic lane color index for palette lookup (`color_index % palette.len()`).
    pub color_index: usize,
    /// Semantic role of this segment.
    pub kind: SegmentKind,
}

/// Computed metro-lane geometry for a single commit row in a virtualized graph view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphRow {
    /// Commit OID corresponding to this row.
    pub commit_hash: String,
    /// 0-based lane column where the commit dot is placed.
    pub column: usize,
    /// Deterministic color index of the commit's lane.
    pub color_index: usize,
    /// Whether this commit has more than one parent.
    pub is_merge: bool,
    /// Whether this commit has zero parents (root commit).
    pub is_root: bool,
    /// Total number of lanes occupied on this row (useful for horizontal layout sizing).
    pub active_lanes: usize,
    /// All pass-through, merge, and collapse segments to draw for this row.
    pub segments: Vec<LaneSegment>,
}

#[derive(Debug, Clone)]
struct ActiveLane {
    target_hash: String,
    color_index: usize,
}

/// Computes deterministic metro-lane layout rows for a topologically ordered slice of commits.
///
/// Each commit is routed into its leftmost matching active lane (collapsing any duplicate
/// lanes targeting the same commit hash), first parents inherit the commit's column and color,
/// and secondary merge parents reuse an existing matching lane or allocate the leftmost free
/// column with a fresh color index.
#[must_use]
pub fn compute_graph_lanes(commits: &[CommitNode]) -> Vec<GraphRow> {
    let mut rows = Vec::with_capacity(commits.len());
    let mut lanes: Vec<Option<ActiveLane>> = Vec::new();
    let mut next_color: usize = 0;

    for node in commits {
        let mut matching_cols = Vec::new();
        for (col, slot) in lanes.iter().enumerate() {
            if let Some(lane) = slot
                && lane.target_hash == node.hash
            {
                matching_cols.push(col);
            }
        }

        let mut segments = Vec::with_capacity(lanes.len() + node.parents.len());

        let (commit_col, commit_color) = if let Some(&primary_col) = matching_cols.first() {
            let color = lanes[primary_col]
                .as_ref()
                .map_or(0, |lane| lane.color_index);

            for &extra_col in matching_cols.iter().skip(1) {
                if let Some(extra_lane) = lanes[extra_col].take() {
                    segments.push(LaneSegment {
                        from_col: extra_col,
                        to_col: primary_col,
                        color_index: extra_lane.color_index,
                        kind: SegmentKind::BranchCollapse,
                    });
                }
            }

            (primary_col, color)
        } else {
            let col = allocate_free_lane(&mut lanes);
            let color = next_color;
            next_color += 1;
            (col, color)
        };

        // Pass-through segments for all active lanes unaffected by this commit.
        for (col, slot) in lanes.iter().enumerate() {
            if col == commit_col {
                continue;
            }
            if let Some(lane) = slot {
                segments.push(LaneSegment {
                    from_col: col,
                    to_col: col,
                    color_index: lane.color_index,
                    kind: SegmentKind::Straight,
                });
            }
        }

        // Route outgoing edges to parents.
        if node.parents.is_empty() {
            lanes[commit_col] = None;
        } else {
            let first_parent = &node.parents[0];
            lanes[commit_col] = Some(ActiveLane {
                target_hash: first_parent.clone(),
                color_index: commit_color,
            });
            segments.push(LaneSegment {
                from_col: commit_col,
                to_col: commit_col,
                color_index: commit_color,
                kind: SegmentKind::CommitToParent,
            });

            for parent_hash in node.parents.iter().skip(1) {
                if let Some((existing_col, existing_color)) =
                    find_lane_by_target(&lanes, parent_hash)
                {
                    segments.push(LaneSegment {
                        from_col: commit_col,
                        to_col: existing_col,
                        color_index: existing_color,
                        kind: SegmentKind::MergeIn,
                    });
                } else {
                    let branch_col = allocate_free_lane(&mut lanes);
                    let branch_color = next_color;
                    next_color += 1;
                    lanes[branch_col] = Some(ActiveLane {
                        target_hash: parent_hash.clone(),
                        color_index: branch_color,
                    });
                    segments.push(LaneSegment {
                        from_col: commit_col,
                        to_col: branch_col,
                        color_index: branch_color,
                        kind: SegmentKind::MergeIn,
                    });
                }
            }
        }

        trim_trailing_empty_lanes(&mut lanes);

        let max_segment_col = segments
            .iter()
            .map(|seg| seg.from_col.max(seg.to_col))
            .max()
            .unwrap_or(commit_col);
        let active_lanes = lanes.len().max(commit_col + 1).max(max_segment_col + 1);

        rows.push(GraphRow {
            commit_hash: node.hash.clone(),
            column: commit_col,
            color_index: commit_color,
            is_merge: node.parents.len() > 1,
            is_root: node.parents.is_empty(),
            active_lanes,
            segments,
        });
    }

    rows
}

/// Returns the maximum lane width across a slice of computed [`GraphRow`]s.
#[must_use]
pub fn max_graph_lanes(rows: &[GraphRow]) -> usize {
    rows.iter().map(|row| row.active_lanes).max().unwrap_or(0)
}

fn allocate_free_lane(lanes: &mut Vec<Option<ActiveLane>>) -> usize {
    if let Some(pos) = lanes.iter().position(Option::is_none) {
        pos
    } else {
        lanes.push(None);
        lanes.len() - 1
    }
}

fn find_lane_by_target(lanes: &[Option<ActiveLane>], target_hash: &str) -> Option<(usize, usize)> {
    lanes.iter().enumerate().find_map(|(col, slot)| {
        let lane = slot.as_ref()?;
        if lane.target_hash == target_hash {
            Some((col, lane.color_index))
        } else {
            None
        }
    })
}

fn trim_trailing_empty_lanes(lanes: &mut Vec<Option<ActiveLane>>) {
    while matches!(lanes.last(), Some(None)) {
        lanes.pop();
    }
}
