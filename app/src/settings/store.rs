//! Where the app keeps its settings while it runs. Every change goes through here, and so into the file.
use super::Settings;
use std::cell::{Cell, Ref, RefCell};

pub struct Store {
    now: RefCell<Settings>,
    /// Something has changed that is not in the file yet.
    unsaved: Cell<bool>,
}

impl Store {
    pub fn new(settings: Settings) -> Self {
        Self { now: settings.into(), unsaved: false.into() }
    }

    pub fn borrow(&self) -> Ref<'_, Settings> {
        self.now.borrow()
    }

    /// Changes something, and writes it down.
    pub fn change<T>(&self, how: impl FnOnce(&mut Settings) -> T) -> T {
        let result = self.adjust(how);
        self.save();
        result
    }

    /// Changes something that may go on changing, such as a volume. It is written down with the next `save` or `change`.
    pub fn adjust<T>(&self, how: impl FnOnce(&mut Settings) -> T) -> T {
        self.unsaved.set(true);
        how(&mut self.now.borrow_mut())
    }

    /// Whether everything is in the file now. What could not be written is tried again the next time.
    pub fn save(&self) -> bool {
        if self.unsaved.get() {
            self.unsaved.set(self.now.borrow().save().is_err());
        }
        !self.unsaved.get()
    }
}
