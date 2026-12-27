use std::ops::Range;

pub(crate) struct Session {
    stops: Vec<Vec<Range<usize>>>,
    current: usize,
}

impl Session {
    pub fn new(mut stops: Vec<Vec<Range<usize>>>, offset: usize) -> Option<Self> {
        if stops.iter().any(Vec::is_empty) {
            return None;
        }
        for stop in stops.iter_mut().flatten() {
            stop.start += offset;
            stop.end += offset;
        }
        (!stops.is_empty()).then_some(Self { stops, current: 0 })
    }

    pub fn selections(&self) -> &[Range<usize>] {
        &self.stops[self.current]
    }

    pub fn navigate(&mut self, backwards: bool) {
        if backwards {
            self.current = self.current.saturating_sub(1);
        } else if !self.finished() {
            self.current += 1;
        }
    }

    pub fn finished(&self) -> bool {
        self.current + 1 == self.stops.len()
    }

    pub fn contains(&self, range: &Range<usize>) -> bool {
        self.selections()
            .iter()
            .any(|active| active.start <= range.start && range.end <= active.end)
    }

    pub fn edit(&mut self, removed: Range<usize>, new_end: usize) -> bool {
        let Some(occurrence) = self
            .selections()
            .iter()
            .position(|r| r.start <= removed.start && removed.end <= r.end)
        else {
            return false;
        };
        let delta = new_end as isize - removed.end as isize;
        let end = self.selections()[occurrence].end;
        for (index, group) in self.stops.iter_mut().enumerate() {
            for (i, stop) in group.iter_mut().enumerate() {
                if index == self.current && i == occurrence {
                    stop.end = stop.end.saturating_add_signed(delta);
                } else if stop.start >= end {
                    stop.start = stop.start.saturating_add_signed(delta);
                    stop.end = stop.end.saturating_add_signed(delta);
                }
            }
        }
        true
    }
}
