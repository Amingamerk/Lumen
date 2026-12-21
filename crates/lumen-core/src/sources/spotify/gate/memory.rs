//! A saved history that outlives a gate, as the library does.

use std::sync::{Arc, Mutex};

use super::{GateStore, GateStoreError};

#[derive(Clone, Default)]
pub struct MemoryGate {
    pub saved: Arc<Mutex<Option<String>>>,
    pub unreadable: Arc<Mutex<bool>>,
    pub unwritable: Arc<Mutex<bool>>,
}

impl GateStore for MemoryGate {
    fn load(&self) -> Result<Option<String>, GateStoreError> {
        if *self.unreadable.lock().unwrap() {
            return Err(GateStoreError);
        }
        Ok(self.saved.lock().unwrap().clone())
    }

    fn save(&self, history: &str) -> Result<(), GateStoreError> {
        if *self.unwritable.lock().unwrap() {
            return Err(GateStoreError);
        }
        *self.saved.lock().unwrap() = Some(history.to_owned());
        Ok(())
    }
}
