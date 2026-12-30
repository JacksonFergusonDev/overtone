//! App-neutral projection of Overtone's vibes and their present tracks.
//!
//! Serato crates, Rekordbox XML playlists, Rekordbox `master.db` My Tags,
//! Traktor `collection.nml` playlists, and CDJ USB `export.pdb` playlists all
//! derive from the same library vibes. Centralizing the projection here keeps
//! each target decoupled from the others and enforces one shared hierarchy rule:
//!
//! - A vibe with child vibes becomes a [`VibeTreeNode::Folder`] starting with a
//!   same-named [`VibeTreeNode::Playlist`] for its direct tracks (omitted when
//!   empty), followed by its child nodes.
//! - A vibe without child vibes becomes a leaf [`VibeTreeNode::Playlist`].
//! - Missing tracks are always excluded.

use std::collections::BTreeMap;

use overtone_library::Library;
use overtone_model::{Track, TrackId, Vibe, VibeId, VibePath};

use crate::CoreError;

/// Flat representation of one vibe and its present tracks in library order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VibeEntry {
    pub id: VibeId,
    pub path: VibePath,
    pub tracks: Vec<TrackId>,
}

/// One node in the app-neutral playlist tree projected from vibes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VibeTreeNode<T = TrackId> {
    Folder {
        name: String,
        children: Vec<VibeTreeNode<T>>,
    },
    Playlist {
        name: String,
        tracks: Vec<T>,
    },
}

/// What makes two spellings of a vibe's segment name the same vibe.
fn slug(name: &str) -> String {
    VibePath::parse(name).map_or_else(|_| name.to_string(), |path| path.slug())
}

/// One vibe in the hierarchy before leaf/folder playlist projection.
#[derive(Debug, Clone)]
struct RawVibeNode {
    name: String,
    slug: String,
    vibe_path: Option<VibePath>,
    /// Present tracks assigned directly to this vibe.
    track_ids: Vec<TrackId>,
    children: Vec<RawVibeNode>,
}

impl RawVibeNode {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            slug: slug(name),
            vibe_path: None,
            track_ids: Vec::new(),
            children: Vec::new(),
        }
    }

    /// The node at `segments` below this one, created as needed. A name
    /// matches in any spelling, since older libraries hold children whose
    /// path spells the parent differently.
    fn descend(&mut self, segments: &[String]) -> &mut RawVibeNode {
        let Some((first, rest)) = segments.split_first() else {
            return self;
        };
        let wanted = slug(first);
        let existing = self.children.iter().position(|c| c.slug == wanted);
        let index = existing.unwrap_or(self.children.len());
        if existing.is_none() {
            self.children.push(RawVibeNode::new(first));
        }
        self.children[index].descend(rest)
    }

    /// Projects this node into a [`VibeTreeNode`].
    ///
    /// `map_tracks` converts each vibe's direct [`TrackId`]s into the target
    /// representation (for example, `u32` IDs, Traktor keys, or USB track
    /// indices). When a vibe has child vibes, a same-named leaf playlist for
    /// its direct tracks is placed first only if `map_tracks` returns at least
    /// one item.
    fn project<T>(
        &self,
        map_tracks: &mut impl FnMut(Option<&VibePath>, &[TrackId]) -> Vec<T>,
    ) -> VibeTreeNode<T> {
        let tracks = map_tracks(self.vibe_path.as_ref(), &self.track_ids);
        if self.children.is_empty() {
            return VibeTreeNode::Playlist {
                name: self.name.clone(),
                tracks,
            };
        }
        let mut children =
            Vec::with_capacity(self.children.len() + usize::from(!tracks.is_empty()));
        if !tracks.is_empty() {
            children.push(VibeTreeNode::Playlist {
                name: self.name.clone(),
                tracks,
            });
        }
        children.extend(self.children.iter().map(|child| child.project(map_tracks)));
        VibeTreeNode::Folder {
            name: self.name.clone(),
            children,
        }
    }
}

/// App-neutral projection of a library's vibes and present tracks.
#[derive(Debug, Clone)]
pub struct VibeTree {
    flat: Vec<VibeEntry>,
    tracks: Vec<Track>,
    track_index: BTreeMap<TrackId, usize>,
    roots: Vec<RawVibeNode>,
}

impl VibeTree {
    /// Projects all vibes in `library` together with their present tracks.
    pub fn from_library(library: &Library) -> Result<Self, CoreError> {
        let vibes = library.vibes()?;
        let tracks = library.tracks()?;
        Ok(Self::from_parts(vibes, tracks, 0))
    }

    /// Projects a single vibe (and optionally its descendants) rooted at
    /// `root_id`, stripping ancestor path segments above `root_id`.
    pub fn from_vibe_subtree(
        library: &Library,
        root_id: VibeId,
        recursive: bool,
    ) -> Result<Self, CoreError> {
        let root = library.vibe(root_id)?;
        let strip_prefix = root.path.depth().saturating_sub(1);
        let vibes: Vec<Vibe> = library
            .vibes()?
            .into_iter()
            .filter(|v| v.id == root.id || (recursive && root.path.is_ancestor_of(&v.path)))
            .collect();
        let tracks = library.tracks()?;
        Ok(Self::from_parts(vibes, tracks, strip_prefix))
    }

    fn from_parts(vibes: Vec<Vibe>, tracks: Vec<Track>, strip_prefix: usize) -> Self {
        let mut root = RawVibeNode::new("");
        let mut segments_by_vibe: BTreeMap<VibeId, Vec<String>> = BTreeMap::new();
        for vibe in &vibes {
            let rel = &vibe.path.segments()[strip_prefix..];
            let node = root.descend(rel);
            node.vibe_path = Some(vibe.path.clone());
            segments_by_vibe.insert(vibe.id, rel.to_vec());
        }

        let mut by_vibe: BTreeMap<VibeId, Vec<TrackId>> = BTreeMap::new();
        let mut kept_tracks = Vec::new();
        let mut track_index = BTreeMap::new();
        for track in tracks.into_iter().filter(|t| t.missing_since.is_none()) {
            let mut in_any = false;
            for &vibe_id in &track.vibes {
                if let Some(rel) = segments_by_vibe.get(&vibe_id) {
                    root.descend(rel).track_ids.push(track.id);
                    by_vibe.entry(vibe_id).or_default().push(track.id);
                    in_any = true;
                }
            }
            if in_any {
                let idx = kept_tracks.len();
                track_index.insert(track.id, idx);
                kept_tracks.push(track);
            }
        }

        let flat = vibes
            .into_iter()
            .map(|vibe| {
                let tracks = by_vibe.remove(&vibe.id).unwrap_or_default();
                VibeEntry {
                    id: vibe.id,
                    path: vibe.path,
                    tracks,
                }
            })
            .collect();

        Self {
            flat,
            tracks: kept_tracks,
            track_index,
            roots: root.children,
        }
    }

    /// Whether there are any vibes in this projection.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// Flat list of vibes in library order, each with its present direct tracks.
    #[must_use]
    pub fn flat_vibes(&self) -> &[VibeEntry] {
        &self.flat
    }

    /// Every present track that belongs to at least one vibe in this tree,
    /// in library path order, each appearing once.
    #[must_use]
    pub fn tracks_in_vibes(&self) -> &[Track] {
        &self.tracks
    }

    /// Looks up a track included in this tree by ID.
    #[must_use]
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.track_index
            .get(&id)
            .and_then(|&idx| self.tracks.get(idx))
    }

    /// Projects the hierarchy into [`VibeTreeNode<TrackId>`] nodes.
    #[must_use]
    pub fn playlists(&self) -> Vec<VibeTreeNode<TrackId>> {
        self.project_playlists(|_, ids| ids.to_vec())
    }

    /// Projects the hierarchy into [`VibeTreeNode<T>`] nodes using `map_tracks`
    /// to resolve each vibe's direct track list.
    pub fn project_playlists<T>(
        &self,
        mut map_tracks: impl FnMut(Option<&VibePath>, &[TrackId]) -> Vec<T>,
    ) -> Vec<VibeTreeNode<T>> {
        self.roots
            .iter()
            .map(|node| node.project(&mut map_tracks))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use overtone_library::ScannedTrack;

    use super::*;

    fn seeded_library() -> (Library, Vec<TrackId>, Vec<VibeId>) {
        let library = Library::open_in_memory().expect("open");
        let mut ids = Vec::new();
        for path in ["/m/a.flac", "/m/b.flac", "/m/c.flac", "/m/d.flac"] {
            let (id, _) = library
                .upsert_scanned(&ScannedTrack {
                    path: path.to_owned(),
                    file_size: 100,
                    ..ScannedTrack::default()
                })
                .expect("track");
            ids.push(id);
        }
        let dubs = library
            .create_vibe(&"Dubs".parse().expect("vibe"))
            .expect("dubs");
        let deep = library
            .create_vibe(&"Dubs/Deep".parse().expect("vibe"))
            .expect("deep");
        let rollers = library
            .create_vibe(&"Dubs/Rollers".parse().expect("vibe"))
            .expect("rollers");
        let house = library
            .create_vibe(&"House".parse().expect("vibe"))
            .expect("house");
        let tech = library
            .create_vibe(&"House/Tech".parse().expect("vibe"))
            .expect("tech");
        let warmup = library
            .create_vibe(&"Warmup".parse().expect("vibe"))
            .expect("warmup");

        // `a` is directly in Dubs and Dubs/Deep.
        // `b` is in Dubs/Deep and Warmup, then marked missing.
        // `c` is in House/Tech (parent House has NO direct tracks).
        // `d` is in no vibe.
        library.assign_vibe(&[ids[0]], dubs.id).expect("assign");
        library
            .assign_vibe(&[ids[0], ids[1]], deep.id)
            .expect("assign");
        library.assign_vibe(&[ids[1]], warmup.id).expect("assign");
        library.assign_vibe(&[ids[2]], tech.id).expect("assign");
        library.set_missing(&[ids[1]], Some(1)).expect("missing");

        (
            library,
            ids,
            vec![dubs.id, deep.id, rollers.id, house.id, tech.id, warmup.id],
        )
    }

    #[test]
    fn projects_parent_with_direct_and_child_vibes_and_excludes_missing_tracks() {
        let (library, ids, _) = seeded_library();
        let tree = VibeTree::from_library(&library).expect("tree");

        assert!(!tree.is_empty());
        let present_ids: Vec<TrackId> = tree.tracks_in_vibes().iter().map(|t| t.id).collect();
        assert_eq!(present_ids, vec![ids[0], ids[2]]);
        assert!(tree.track(ids[0]).is_some());
        assert!(tree.track(ids[1]).is_none(), "missing track excluded");
        assert!(tree.track(ids[3]).is_none(), "unassigned track excluded");

        let playlists = tree.playlists();
        assert_eq!(
            playlists,
            vec![
                VibeTreeNode::Folder {
                    name: "Dubs".into(),
                    children: vec![
                        VibeTreeNode::Playlist {
                            name: "Dubs".into(),
                            tracks: vec![ids[0]],
                        },
                        VibeTreeNode::Playlist {
                            name: "Deep".into(),
                            tracks: vec![ids[0]],
                        },
                        VibeTreeNode::Playlist {
                            name: "Rollers".into(),
                            tracks: vec![],
                        },
                    ],
                },
                VibeTreeNode::Folder {
                    name: "House".into(),
                    children: vec![VibeTreeNode::Playlist {
                        name: "Tech".into(),
                        tracks: vec![ids[2]],
                    }],
                },
                VibeTreeNode::Playlist {
                    name: "Warmup".into(),
                    tracks: vec![],
                },
            ]
        );
    }

    #[test]
    fn flat_vibes_preserves_all_vibes_and_omits_missing_tracks() {
        let (library, ids, _) = seeded_library();
        let tree = VibeTree::from_library(&library).expect("tree");

        let flat: Vec<(String, Vec<TrackId>)> = tree
            .flat_vibes()
            .iter()
            .map(|entry| (entry.path.to_string(), entry.tracks.clone()))
            .collect();
        assert_eq!(
            flat,
            vec![
                ("Dubs".into(), vec![ids[0]]),
                ("Dubs/Deep".into(), vec![ids[0]]),
                ("Dubs/Rollers".into(), vec![]),
                ("House".into(), vec![]),
                ("House/Tech".into(), vec![ids[2]]),
                ("Warmup".into(), vec![]),
            ]
        );
    }

    #[test]
    fn subtree_projection_handles_recursive_and_non_recursive_roots() {
        let (library, ids, vibes) = seeded_library();
        let dubs_id = vibes[0];

        let recursive = VibeTree::from_vibe_subtree(&library, dubs_id, true).expect("recursive");
        assert_eq!(
            recursive.playlists(),
            vec![VibeTreeNode::Folder {
                name: "Dubs".into(),
                children: vec![
                    VibeTreeNode::Playlist {
                        name: "Dubs".into(),
                        tracks: vec![ids[0]],
                    },
                    VibeTreeNode::Playlist {
                        name: "Deep".into(),
                        tracks: vec![ids[0]],
                    },
                    VibeTreeNode::Playlist {
                        name: "Rollers".into(),
                        tracks: vec![],
                    },
                ],
            }]
        );

        let shallow = VibeTree::from_vibe_subtree(&library, dubs_id, false).expect("shallow");
        assert_eq!(
            shallow.playlists(),
            vec![VibeTreeNode::Playlist {
                name: "Dubs".into(),
                tracks: vec![ids[0]],
            }]
        );

        // Nested root (`strip_prefix > 0`): strips parent prefix cleanly.
        let deep_late = library
            .create_vibe(&"Dubs/Deep/Late".parse().expect("path"))
            .expect("deep late");
        library
            .assign_vibe(&[ids[2]], deep_late.id)
            .expect("assign");
        let deep_id = vibes[1];
        let nested = VibeTree::from_vibe_subtree(&library, deep_id, true).expect("nested");
        assert_eq!(
            nested.playlists(),
            vec![VibeTreeNode::Folder {
                name: "Deep".into(),
                children: vec![
                    VibeTreeNode::Playlist {
                        name: "Deep".into(),
                        tracks: vec![ids[0]],
                    },
                    VibeTreeNode::Playlist {
                        name: "Late".into(),
                        tracks: vec![ids[2]],
                    },
                ],
            }]
        );
    }

    #[test]
    fn project_playlists_omits_same_named_leaf_when_mapper_filters_all_direct_tracks() {
        let (library, ids, vibes) = seeded_library();
        let dubs_id = vibes[0];
        let tree = VibeTree::from_vibe_subtree(&library, dubs_id, true).expect("tree");

        let projected = tree.project_playlists(|path, track_ids| {
            // Filter out direct tracks on the parent vibe `Dubs` only.
            if path.is_some_and(|p| p.to_string() == "Dubs") {
                Vec::new()
            } else {
                track_ids.to_vec()
            }
        });
        assert_eq!(
            projected,
            vec![VibeTreeNode::Folder {
                name: "Dubs".into(),
                children: vec![
                    VibeTreeNode::Playlist {
                        name: "Deep".into(),
                        tracks: vec![ids[0]],
                    },
                    VibeTreeNode::Playlist {
                        name: "Rollers".into(),
                        tracks: vec![],
                    },
                ],
            }]
        );
    }

    #[test]
    fn empty_library_produces_empty_tree() {
        let library = Library::open_in_memory().expect("open");
        let tree = VibeTree::from_library(&library).expect("tree");
        assert!(tree.is_empty());
        assert!(tree.flat_vibes().is_empty());
        assert!(tree.tracks_in_vibes().is_empty());
        assert!(tree.playlists().is_empty());
    }

    #[test]
    fn a_parent_spelled_differently_is_one_folder() {
        // As stored before new vibes took their parents' spelling.
        let mut root = RawVibeNode::new("Overtone");
        for path in ["deep-cuts", "Deep Cuts/Late"] {
            root.descend(path.parse::<VibePath>().expect("path").segments());
        }
        let names: Vec<_> = root.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["deep-cuts"]);
        assert_eq!(root.children[0].children[0].name, "Late");
    }
}
