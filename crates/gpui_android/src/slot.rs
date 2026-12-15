use std::cell::RefCell;

/// A callback that GPUI may replace from inside itself: it is taken out while running and
/// restored afterwards unless the callback installed a new one.
pub(crate) struct Slot<F>(RefCell<Option<F>>);

impl<F> Default for Slot<F> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<F> Slot<F> {
    pub fn set(&self, f: F) {
        *self.0.borrow_mut() = Some(f);
    }
    pub fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }
    pub fn with(&self, run: impl FnOnce(&mut F)) {
        let taken = self.0.borrow_mut().take();
        if let Some(mut f) = taken {
            run(&mut f);
            let mut slot = self.0.borrow_mut();
            if slot.is_none() {
                *slot = Some(f);
            }
        }
    }
}
