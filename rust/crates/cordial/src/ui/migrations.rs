//! A storage migration as the interactive interfaces run it. While it lasts it owns every adapter
//! connection: the interface closes its sessions, the worker starts once their ports are
//! released, and nothing opens until the migration ends. Each transition returns what the
//! interface does next with its own backend and presentation.
use cordial_client::migration::{Error, Outcome, Result};
use cordial_protocol::{
    self as p,
    migration::{MigrationEvent, migration_event},
};
use std::collections::HashSet;

/// The migration in progress, and the adapters that migrate again only when asked.
#[derive(Default)]
pub(crate) struct Migrations {
    current: Option<Migration>,
    /// Adapters whose migration the user cancelled.
    declined: HashSet<String>,
}

pub(crate) struct Migration {
    pub(crate) id: String,
    /// The port the adapter was on, where the worker looks first.
    pub(crate) port: String,
    /// The adapter's status when its session closed.
    pub(crate) status: p::Status,
    pub(crate) stage: Stage,
    /// The worker waits for the adapter to return.
    pub(crate) waiting: bool,
    /// Bytes migrated and the total, once the worker knows it.
    pub(crate) progress: Option<(u64, u64)>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Stage {
    /// The sessions are closing; the worker starts once they have released their ports.
    Closing {
        cancelled: bool,
    },
    Running,
    Cancelling,
    /// The worker failed. Nothing opens until the user migrates again or cancels.
    Failed(Error),
}

/// What the interface does after a transition.
pub(crate) enum Next {
    Nothing,
    /// Start the worker.
    Start {
        id: String,
        port: String,
    },
    /// Ask the worker to stop.
    Cancel,
    /// The worker failed; the migration keeps the ports.
    Failed(Error),
    /// The migration is over and the ports are free.
    End {
        id: String,
        port: String,
        how: Ended,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) enum Ended {
    Migrated,
    /// The adapter migrates again only when asked.
    Cancelled,
    /// The interface is quitting.
    Quit,
}

impl Migrations {
    pub(crate) fn current(&self) -> Option<&Migration> {
        self.current.as_ref()
    }

    /// Whether the adapter waits for the user to ask before it migrates.
    pub(crate) fn declined(&self, id: &str) -> bool {
        self.declined.contains(id)
    }

    /// Takes the ports for a migration of the adapter; the interface closes its sessions next.
    pub(crate) fn begin(&mut self, id: String, port: String, status: p::Status) {
        self.declined.remove(&id);
        self.current = Some(Migration {
            id,
            port,
            status,
            stage: Stage::Closing { cancelled: false },
            waiting: false,
            progress: None,
        });
    }

    /// Every session has released its port.
    pub(crate) fn closed(&mut self, quitting: bool) -> Next {
        let Some(m) = &mut self.current else {
            return Next::Nothing;
        };
        match m.stage {
            Stage::Closing { .. } if quitting => self.end(Ended::Quit),
            Stage::Closing { cancelled: true } => self.end(Ended::Cancelled),
            Stage::Closing { cancelled: false } => m.retry(),
            _ => Next::Nothing,
        }
    }

    /// Tries a failed migration again.
    pub(crate) fn retry(&mut self) -> Next {
        match &mut self.current {
            Some(m) if matches!(m.stage, Stage::Failed(_)) => m.retry(),
            _ => Next::Nothing,
        }
    }

    /// The user cancels: a running worker is asked to stop, and a failed migration ends.
    pub(crate) fn cancel(&mut self) -> Next {
        let Some(m) = &mut self.current else {
            return Next::Nothing;
        };
        match m.stage {
            Stage::Running => {
                m.stage = Stage::Cancelling;
                Next::Cancel
            }
            Stage::Closing { ref mut cancelled } => {
                *cancelled = true;
                Next::Nothing
            }
            Stage::Cancelling => Next::Nothing,
            Stage::Failed(_) => self.end(Ended::Cancelled),
        }
    }

    /// The interface quits: a running worker is asked to stop and waited for, and a failed
    /// migration ends at once.
    pub(crate) fn quit(&mut self) -> Next {
        match self.current.as_ref().map(|m| &m.stage) {
            Some(Stage::Running) => self.cancel(),
            Some(Stage::Failed(_)) => self.end(Ended::Quit),
            _ => Next::Nothing,
        }
    }

    /// Returns true when the shell should announce that the worker is waiting for the adapter.
    pub(crate) fn event(&mut self, event: MigrationEvent) -> bool {
        let Some(m) = &mut self.current else {
            return false;
        };
        match event.event {
            Some(migration_event::Event::Waiting(_)) => !std::mem::replace(&mut m.waiting, true),
            Some(migration_event::Event::Progress(p)) => {
                m.waiting = false;
                m.progress = (p.total_bytes > 0).then_some((p.completed_bytes, p.total_bytes));
                false
            }
            _ => false,
        }
    }

    /// The worker exited with its result. A cancellation the user asked for ends the migration
    /// however the worker ended.
    pub(crate) fn finished(&mut self, result: Result<Outcome>, quitting: bool) -> Next {
        let Some(m) = &mut self.current else {
            return Next::Nothing;
        };
        match result {
            _ if quitting => self.end(Ended::Quit),
            Ok(Outcome::Success) => self.end(Ended::Migrated),
            Ok(Outcome::Cancelled) => self.end(Ended::Cancelled),
            Err(_) if m.stage == Stage::Cancelling => self.end(Ended::Cancelled),
            Err(e) => {
                m.stage = Stage::Failed(e.clone());
                m.waiting = false;
                Next::Failed(e)
            }
        }
    }

    fn end(&mut self, how: Ended) -> Next {
        let Some(m) = self.current.take() else {
            return Next::Nothing;
        };
        if how == Ended::Cancelled {
            self.declined.insert(m.id.clone());
        }
        Next::End {
            id: m.id,
            port: m.port,
            how,
        }
    }
}

impl Migration {
    fn retry(&mut self) -> Next {
        self.stage = Stage::Running;
        self.waiting = false;
        self.progress = None;
        Next::Start {
            id: self.id.clone(),
            port: self.port.clone(),
        }
    }
}
