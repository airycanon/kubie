use std::fs::DirBuilder;
use std::{collections::HashMap, panic::UnwindSafe};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::ioutil;

pub mod paths {
    use std::path::{Path, PathBuf};

    use lazy_static::lazy_static;

    lazy_static! {
        static ref KUBIE_DATA_DIR: PathBuf = {
            let base_data_dir = dirs::data_local_dir().expect("Could not get local data dir");
            base_data_dir.join("kubie")
        };
        static ref KUBIE_STATE_PATH: PathBuf = KUBIE_DATA_DIR.join("state.json");
        static ref KUBIE_STATE_LOCK_PATH: PathBuf = KUBIE_DATA_DIR.join(".state.json.lock");
    }

    #[inline]
    pub fn data_dir() -> &'static Path {
        &KUBIE_DATA_DIR
    }

    #[inline]
    pub fn state() -> &'static Path {
        &KUBIE_STATE_PATH
    }

    #[inline]
    pub fn state_lock() -> &'static Path {
        &KUBIE_STATE_LOCK_PATH
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct State {
    /// The most recently entered context across all sessions.
    pub last_context: Option<String>,

    /// The context entered before `last_context` (always distinct from `last_context`).
    #[serde(default)]
    pub previous_context: Option<String>,

    /// This map stores the last namespace in which a context was used, in order to restore the namespace
    /// when the context is entered again.
    ///
    /// The key represents the name of the context and the value is the namespace's name.
    pub namespace_history: HashMap<String, Option<String>>,
}

impl State {
    pub fn record_context(&mut self, ctx: String, ns: Option<String>) {
        if ns.is_some() {
            self.namespace_history.insert(ctx.clone(), ns);
        }
        if self.last_context.as_deref() != Some(ctx.as_str()) {
            self.previous_context = self.last_context.take();
            self.last_context = Some(ctx);
        }
    }

    pub fn fallback_last_context(&self, current: Option<&str>) -> Option<&str> {
        match current {
            Some(cur) => [self.last_context.as_deref(), self.previous_context.as_deref()]
                .into_iter()
                .flatten()
                .find(|&ctx| ctx != cur),
            None => self.last_context.as_deref(),
        }
    }

    /// Loads the state.json from the filesystem, waiting for a file lock to ensure no other
    /// concurrent Kubie processes are accessing/writing the file at the same time.
    pub fn load() -> Result<State> {
        Self::access(Ok)
    }

    /// Takes a closure that allows for modifications of the state. Automatically handles
    /// locking/unlocking and saving after execution of the closure.
    pub fn modify<F: FnOnce(&mut State) -> Result<()> + UnwindSafe>(func: F) -> Result<()> {
        Self::access(|mut state| {
            func(&mut state)?;
            state.save()?;
            Ok(())
        })
    }

    fn access<R, F: FnOnce(State) -> Result<R> + UnwindSafe>(func: F) -> Result<R> {
        // Create directory where state and lock will live.
        DirBuilder::new()
            .recursive(true)
            .create(paths::data_dir())
            .with_context(|| format!("Could not create data dir: {}", paths::data_dir().display()))?;

        ioutil::file_lock(paths::state_lock(), || {
            State::read_and_parse()
                .with_context(|| format!("Could not load state file: {}", paths::state().display()))
                .and_then(func)
        })
    }

    fn read_and_parse() -> Result<State> {
        if !paths::state().exists() {
            return Ok(State::default());
        }
        ioutil::read_json(paths::state())
            .with_context(|| format!("Failed to read state from '{}'", paths::state().display()))
    }

    fn save(&self) -> Result<()> {
        ioutil::write_json(paths::state(), self)
            .with_context(|| format!("Failed to write state to '{}'", paths::state().display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_record_and_fallback_last_context() {
        let mut state = State::default();
        assert_eq!(state.fallback_last_context(None), None);

        // First context ever entered.
        state.record_context("ctx-a".into(), Some("ns-a".into()));
        assert_eq!(state.last_context.as_deref(), Some("ctx-a"));
        assert_eq!(state.previous_context, None);
        assert_eq!(state.fallback_last_context(None), Some("ctx-a"));
        assert_eq!(state.fallback_last_context(Some("ctx-a")), None);

        // Entering a second distinct context shifts previous_context.
        state.record_context("ctx-b".into(), None);
        assert_eq!(state.last_context.as_deref(), Some("ctx-b"));
        assert_eq!(state.previous_context.as_deref(), Some("ctx-a"));
        // Outside a kubie shell: returns most recently used context ("ctx-b").
        assert_eq!(state.fallback_last_context(None), Some("ctx-b"));
        // Inside a new kubie shell currently on "ctx-b": falls back to distinct "ctx-a".
        assert_eq!(state.fallback_last_context(Some("ctx-b")), Some("ctx-a"));

        // Re-entering "ctx-b" does not clobber previous_context.
        state.record_context("ctx-b".into(), Some("ns-b".into()));
        assert_eq!(state.last_context.as_deref(), Some("ctx-b"));
        assert_eq!(state.previous_context.as_deref(), Some("ctx-a"));
        assert_eq!(state.fallback_last_context(Some("ctx-b")), Some("ctx-a"));

        // Switching to "ctx-c" from another shell means a shell still on "ctx-b" falls back to "ctx-c".
        state.record_context("ctx-c".into(), None);
        assert_eq!(state.fallback_last_context(Some("ctx-b")), Some("ctx-c"));
    }

    #[test]
    fn test_deserialize_legacy_state_without_previous_context() {
        let legacy: State =
            serde_json::from_str(r#"{"last_context":"prod","namespace_history":{"prod":"default"}}"#).unwrap();
        assert_eq!(legacy.last_context.as_deref(), Some("prod"));
        assert_eq!(legacy.previous_context, None);
    }
}
