use std::ops::Range;

pub(crate) struct Session {
    stops: Vec<Range<usize>>,
    current: usize,
}

impl Session {
    pub fn new(mut stops: Vec<Range<usize>>, offset: usize) -> Option<Self> {
        for stop in &mut stops {
            stop.start += offset;
            stop.end += offset;
        }
        (!stops.is_empty()).then_some(Self { stops, current: 0 })
    }

    pub fn selection(&self) -> Range<usize> {
        self.stops[self.current].clone()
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
        let active = &self.stops[self.current];
        active.start <= range.start && range.end <= active.end
    }

    pub fn edit(&mut self, removed: Range<usize>, new_end: usize) -> bool {
        if !self.contains(&removed) {
            return false;
        }
        let delta = new_end as isize - removed.end as isize;
        let end = self.stops[self.current].end;
        for (index, stop) in self.stops.iter_mut().enumerate() {
            if index == self.current {
                stop.end = stop.end.saturating_add_signed(delta);
            } else if stop.start >= end {
                stop.start = stop.start.saturating_add_signed(delta);
                stop.end = stop.end.saturating_add_signed(delta);
            }
        }
        true
    }
}
