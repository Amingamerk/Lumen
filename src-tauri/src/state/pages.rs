//! The page of the hit that is open: opening it, asking for its songs and
//! taking the answer.

use uuid::Uuid;

use crate::catalog::{Hit, HitPageView, PageStatus, Track};
use crate::sources::youtube::{GateError, ServiceError};

use super::page::{Asking, FAILURES, OpenedPage};
use super::search::SERVICES;
use super::{AppState, PageAsk, StateError};

impl AppState {
    /// The album, artist or playlist among the live results, or the page that
    /// is open, if it has a page to open.
    fn openable_hit(&self, id: Uuid) -> Option<&Hit> {
        let search = &self.search;
        let opened = self.opened.iter().map(|page| &page.hit);
        SERVICES
            .iter()
            .find_map(|&service| search.share(service).found.hit(id))
            .or_else(|| opened.into_iter().find(|hit| hit.id == id))
            .filter(|hit| hit.page.is_some())
    }

    /// Makes the hit `id` the page that is open, unless it already is. A page
    /// that failed before keeps its failure, so nothing is sent until the user
    /// asks for a retry.
    pub(super) fn open_hit(&mut self, id: Uuid) -> Result<(), StateError> {
        if self.opened.as_ref().is_some_and(|page| page.hit.id == id) {
            return Ok(());
        }
        let hit = self
            .openable_hit(id)
            .cloned()
            .ok_or(StateError::NoPage { id })?;
        self.open_page(hit);
        Ok(())
    }

    pub(super) fn open_page(&mut self, hit: Hit) {
        if self
            .opened
            .as_ref()
            .is_some_and(|page| page.hit.id == hit.id)
        {
            return;
        }
        let status = self
            .failures
            .iter()
            .find(|(failed, _)| *failed == hit.id)
            .map_or(PageStatus::Loading, |(_, status)| *status);
        self.opened = Some(OpenedPage {
            hit,
            status,
            tracks: Vec::new(),
            out: None,
        });
    }

    /// What the page of the hit `id` needs: its songs if they are held, or the
    /// hit to ask the service about. The page has to be the one that is open. A
    /// failure is shown again rather than asked again, unless `again` says the
    /// user asked for a retry.
    pub fn page_for(&mut self, id: Uuid, again: bool) -> Result<PageAsk, StateError> {
        let page = self
            .opened
            .as_mut()
            .filter(|page| page.hit.id == id)
            .ok_or(StateError::NoPage { id })?;
        if page.status == PageStatus::Loading
            && let Some(out) = page.out.as_ref().filter(|out| out.is_out())
        {
            return Ok(PageAsk::Wait(out.clone()));
        }
        let held = match page.status {
            PageStatus::Ready | PageStatus::Empty => true,
            PageStatus::Offline | PageStatus::Unexpected | PageStatus::Blocked => !again,
            PageStatus::Loading => false,
        };
        if held {
            return Ok(PageAsk::Done(page.view()));
        }
        page.status = PageStatus::Loading;
        let (asking, landing) = Asking::new();
        page.out = Some(landing);
        Ok(PageAsk::Ask(page.hit.clone(), asking))
    }

    /// The songs of the open page `id`, in the order it lists them, or those
    /// of one `album` among them. Refused unless that page is the one that is
    /// open and its songs are in.
    pub fn page_tracks(&self, id: Uuid, album: Option<&str>) -> Result<Vec<Track>, StateError> {
        let page = self
            .opened
            .as_ref()
            .filter(|page| page.hit.id == id && page.status == PageStatus::Ready)
            .ok_or(StateError::NoPage { id })?;
        let listed = page.tracks.iter();
        Ok(listed
            .filter(|track| album.is_none_or(|name| track.album.as_deref() == Some(name)))
            .cloned()
            .collect())
    }

    /// Whether the page of `id` is still the one that is open, as a request for
    /// its songs waits its turn.
    pub fn is_page_wanted(&self, id: Uuid) -> bool {
        self.opened.as_ref().is_some_and(|page| page.hit.id == id)
    }

    /// Takes the answer to a request for the songs of the page `id`. An answer
    /// for a page that is no longer open is refused.
    pub fn finish_page(
        &mut self,
        id: Uuid,
        outcome: Result<Vec<Track>, ServiceError>,
    ) -> Result<HitPageView, StateError> {
        let page = self
            .opened
            .as_mut()
            .filter(|page| page.hit.id == id)
            .ok_or(StateError::NoPage { id })?;
        page.out = None;
        page.status = match outcome {
            Ok(tracks) => {
                page.status = if tracks.is_empty() {
                    PageStatus::Empty
                } else {
                    PageStatus::Ready
                };
                page.tracks = tracks;
                page.status
            }
            Err(ServiceError::Offline) => PageStatus::Offline,
            Err(
                ServiceError::Unexpected
                | ServiceError::NoClientId
                | ServiceError::Unsaved
                | ServiceError::Unreadable,
            ) => PageStatus::Unexpected,
            Err(ServiceError::Gate(GateError::Superseded)) => PageStatus::Loading,
            Err(
                ServiceError::Disconnected
                | ServiceError::Expired
                | ServiceError::Gate(GateError::CoolingDown | GateError::Paused)
                | ServiceError::Rejected
                | ServiceError::RateLimited
                | ServiceError::Blocked
                | ServiceError::SearchPaused
                | ServiceError::Changed,
            ) => PageStatus::Blocked,
        };
        let view = page.view();
        self.failures.retain(|(failed, _)| *failed != id);
        if matches!(
            view.status,
            PageStatus::Offline | PageStatus::Unexpected | PageStatus::Blocked
        ) {
            if self.failures.len() >= FAILURES {
                self.failures.remove(0);
            }
            self.failures.push((id, view.status));
        }
        Ok(view)
    }
}
