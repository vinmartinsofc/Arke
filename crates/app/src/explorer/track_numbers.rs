//! Audio metadata in the Details columns and a sort by Track #.
//!
//! The Windows property handler is read in the thumbnail host on a background thread. The visible
//! rows are read first; sorting waits for every audio file in the folder so rows don't jump while
//! metadata arrives. Other files and audio without a track number count as unknown.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use arke_core::{Entry, Gen, SortColumn};
use gpui::{Context, SharedString};

use super::{AppEvent, Explorer, ViewMode, spawn_thread};
use crate::prefs::Col;
use crate::shell::Shell;

const READ_AHEAD_ROWS: usize = 12;
const FIRST_SCREEN_ROWS: usize = 60;
const BATCH: usize = 24;

pub(crate) type Found = Vec<(Arc<str>, Option<SystemTime>, u64, Option<arke_core::media_info::MediaDetails>)>;
type File = (Arc<str>, Option<SystemTime>, u64);

#[derive(Clone, Debug)]
struct Known {
    details: Option<arke_core::media_info::MediaDetails>,
    modified: Option<SystemTime>,
    bytes: u64,
}

impl Known {
    fn fits(&self, entry: &Entry) -> bool {
        self.modified == entry.modified         && self.bytes == entry.size
    }
}

#[derive(Default)]
pub(super) struct TrackNumbers {
    dir: Option<PathBuf>,
    token: u64,
    cancel: Arc<AtomicBool>,
    known: HashMap<Arc<str>, Known>,
    pending: HashSet<Arc<str>>,
    revision: u64,
    scanned: Option<(Gen, u64)>,
    settled: Option<(Gen, u64)>,
}

impl TrackNumbers {
    fn reset(&mut self, dir: PathBuf) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.dir = Some(dir);
        self.token += 1;
        self.known.clear();
        self.pending.clear();
        self.scanned = None;
        self.settled = None;
        self.revision += 1;
    }

    fn stop(&mut self) {
        if !self.pending.is_empty() {
            self.cancel.store(true, Ordering::Relaxed);
            self.pending.clear();
        }
        self.scanned = None;
        self.settled = None;
    }

    fn live_cancel(&mut self) -> Arc<AtomicBool> {
        if self.cancel.load(Ordering::Relaxed) {
            self.cancel = Arc::default();
        }
        Arc::clone(&self.cancel)
    }

    fn of(&self, entry: &Entry) -> Option<u32> {
        self.known
            .get(&entry.name)
            .filter(|known| known.fits(entry))
            .and_then(|known| known.details.as_ref())
            .and_then(|details| details.track_number)
    }

    pub(super) fn title(&self, entry: &Entry) -> Option<&str> {
        self.known
            .get(&entry.name)
            .filter(|known| known.fits(entry))
            .and_then(|known| known.details.as_ref())
            .and_then(|details| details.music.title.as_deref())
    }

    pub(super) fn artist(&self, entry: &Entry) -> Option<&str> {
        self.known
            .get(&entry.name)
            .filter(|known| known.fits(entry))
            .and_then(|known| known.details.as_ref())
            .and_then(|details| details.music.artist.as_deref())
    }

    pub(super) fn album(&self, entry: &Entry) -> Option<&str> {
        self.known
            .get(&entry.name)
            .filter(|known| known.fits(entry))
            .and_then(|known| known.details.as_ref())
            .and_then(|details| details.music.album.as_deref())
    }

    pub(super) fn genre(&self, entry: &Entry) -> Option<&str> {
        self.known
            .get(&entry.name)
            .filter(|known| known.fits(entry))
            .and_then(|known| known.details.as_ref())
            .and_then(|details| details.music.genre.as_deref())
    }

    pub(super) fn year(&self, entry: &Entry) -> Option<&str> {
        self.known
            .get(&entry.name)
            .filter(|known| known.fits(entry))
            .and_then(|known| known.details.as_ref())
            .and_then(|details| details.music.year.as_deref())
    }

    fn has_read(&self, entry: &Entry) -> bool {
        self.known
            .get(&entry.name)
            .is_some_and(|known| known.fits(entry))
    }

    fn missing(&self, entry: &Entry) -> bool {
        arke_core::filetype::file_kind(entry) == arke_core::filetype::FileKind::Audio
            && !entry.is_cloud_placeholder()
            && entry.size > 0
            && !self.has_read(entry)
            && !self.pending.contains(&entry.name)
    }

    pub(super) fn numbers(&self) -> HashMap<Arc<str>, u32> {
        self.known
            .iter()
            .filter_map(|(name, known)| {
                known.details.as_ref()
                    .and_then(|details| details.track_number)
                    .map(|track| (Arc::clone(name), track))
            })
            .collect()
    }

    pub(super) fn sort_revision(&self, generation: Gen, version: u64) -> Option<u64> {
        (self.settled == Some((generation, version))).then_some(self.revision)
    }

    pub(super) fn ordered(&mut self, generation: Gen, version: u64) {
        if self.settled.is_some() {
            self.settled = Some((generation, version));
            self.scanned = Some((generation, version));
        }
    }
}

impl Explorer {
    pub(super) fn track_number_text(&self, entry: &Entry) -> SharedString {
        self.track_numbers
            .of(entry)
            .map_or_else(|| SharedString::from(""), |n| n.to_string().into())
    }

    pub(super) fn music_text(
        &self,
        entry: &Entry,
        col: Col,
    ) -> SharedString {
        let text = match col {
            Col::Title => self.track_numbers.title(entry),
            Col::Artist => self.track_numbers.artist(entry),
            Col::Album => self.track_numbers.album(entry),
            Col::Genre => self.track_numbers.genre(entry),
            Col::Year => self.track_numbers.year(entry),
            _ => None,
        };
        text.map_or_else(|| SharedString::from(""), SharedString::from)
    }

    pub(super) fn sync_track_numbers(&mut self, cx: &mut Context<Self>) {
        let sorting = self.sort.uses(SortColumn::TrackNumber);
        let shown = self.view_mode == ViewMode::Details
            && [
                Col::TrackNumber,
                Col::Title,
                Col::Artist,
                Col::Album,
                Col::Genre,
                Col::Year,
            ]
            .into_iter()
            .any(Col::shown);
        if self.search.mode || !(sorting || shown) {
            self.track_numbers.stop();
            return;
        }
        let Some(model) = &self.model else { return };
        let (dir, listing) = (model.path.clone(), (model.generation, model.version));
        let all = Arc::clone(&model.entries);
        if self.track_numbers.dir.as_deref() != Some(dir.as_path()) {
            self.track_numbers.reset(dir.clone());
        }
        if !self.media_ok(&dir, cx) {
            self.track_numbers.stop();
            return;
        }

        let mut batch = Vec::new();
        let mut ask = |tracks: &mut TrackNumbers, entry: &Entry| {
            if tracks.missing(entry) {
                tracks.pending.insert(Arc::clone(&entry.name));
                batch.push((Arc::clone(&entry.name), entry.modified, entry.size));
            }
        };
        if shown && let Some(view) = self.view() {
            let rows = self.rows_on_screen(&self.scroll);
            let rows = if rows.is_empty() {
                0..FIRST_SCREEN_ROWS
            } else {
                rows.start..rows.end + READ_AHEAD_ROWS
            };
            let items: Vec<usize> = rows.filter_map(|row| self.item_at_row(row)).collect();
            for entry in items.into_iter().filter_map(|ix| view.get(ix)) {
                ask(&mut self.track_numbers, entry);
            }
        }

        let mut now_settled = None;
        if sorting {
            if self.track_numbers.scanned != Some(listing) {
                for entry in all.iter() {
                    ask(&mut self.track_numbers, entry);
                }
                self.track_numbers.scanned = Some(listing);
            }
            if self.track_numbers.pending.is_empty() {
                now_settled = Some(listing);
            }
        }
        let was_settled = self.track_numbers.settled;
        self.track_numbers.settled = now_settled;
        if !batch.is_empty() {
            let shell = Arc::clone(&self.services.shell);
            let tx = self.events_tx.clone();
            let cancel = self.track_numbers.live_cancel();
            let token = self.track_numbers.token;
            spawn_thread("track-number-metadata", move || {
                read_all(&batch, &dir, shell.as_ref(), &cancel, |found| {
                    tx.send(AppEvent::TrackNumbers { token, found }).is_ok()
                });
            });
        }
        if was_settled != now_settled && sorting {
            self.ensure_sorted(cx);
        }
    }

    pub(super) fn track_numbers_arrived(
        &mut self,
        token: u64,
        found: Found,
        cx: &mut Context<Self>,
    ) {
        if self.track_numbers.token != token {
            return;
        }
        for (name, modified, bytes, track) in found {
            self.track_numbers.pending.remove(&name);
            self.track_numbers.known.insert(
                name,
                Known {
                    details: track,
                    modified,
                    bytes,
                },
            );
        }
        self.track_numbers.revision += 1;
        cx.notify();
    }
}

fn read_all(
    items: &[File],
    dir: &std::path::Path,
    shell: &dyn Shell,
    cancel: &AtomicBool,
    mut send: impl FnMut(Found) -> bool,
) {
    for chunk in items.chunks(BATCH) {
        let mut found = Vec::with_capacity(chunk.len());
        for (name, modified, bytes) in chunk {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let path = dir.join(&**name);
            let entry = Entry::new(
                name.clone(),
                arke_core::EntryKind::File,
                *bytes,
                *modified,
                0,
            );
            let details = super::preview::media_details_for_entry(shell, &path, &entry);
            found.push((
                Arc::clone(name),
                *modified,
                *bytes,
                details,
            ));
        }
        if !send(found) {
            return;
        }
    }
}
