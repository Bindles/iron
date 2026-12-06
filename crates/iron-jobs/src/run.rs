//! The shared retry loop, so the memory and inline adapters attempt a job
//! the same way.

use crate::job::{Job, Outcome};

/// A job plus the attempts it has used. The adapters own one of these
/// while a job is being run, which is what makes a retry repeat `perform`
/// on the same value.
pub(crate) struct Runner {
    job: Box<dyn Job>,
    queue: &'static str,
    attempts: u32,
    max_attempts: u32,
}

impl Runner {
    /// Take the job and read the two facts the queue needs from it once,
    /// before any attempt can change its state.
    pub(crate) fn new(job: Box<dyn Job>) -> Runner {
        Runner::resume(job, 0)
    }

    /// Resume a job whose earlier attempts are stored, as a persistent
    /// adapter does after a restart.
    ///
    /// `attempts` is how many calls to `perform` already happened; the next
    /// attempt is `attempts + 1`, so the job's own attempt limit still
    /// counts from the first call.
    pub(crate) fn resume(job: Box<dyn Job>, attempts: u32) -> Runner {
        let queue = job.queue();
        // A job that asks for zero attempts still runs once: a queue that
        // silently skipped it would report success without doing any work.
        let max_attempts = job.max_attempts().max(1);
        Runner {
            job,
            queue,
            attempts,
            max_attempts,
        }
    }

    pub(crate) fn queue(&self) -> &'static str {
        self.queue
    }

    /// How many attempts have been made, including the ones stored before a
    /// resume. The memory adapter uses this to choose a retry delay.
    pub(crate) fn attempts(&self) -> u32 {
        self.attempts
    }

    /// Make one attempt, or report the final outcome.
    ///
    /// `None` means the attempt failed and another is permitted; the
    /// adapter may wait before calling this again.
    pub(crate) fn attempt(&mut self) -> Option<Outcome> {
        self.attempts += 1;
        match self.job.perform() {
            Ok(()) => Some(Outcome::Succeeded {
                queue: self.queue,
                attempts: self.attempts,
            }),
            Err(error) if self.job.discard_on(&error) => Some(Outcome::Discarded {
                queue: self.queue,
                attempts: self.attempts,
                error,
            }),
            Err(_) if self.attempts < self.max_attempts => None,
            Err(error) => Some(Outcome::Failed {
                queue: self.queue,
                attempts: self.attempts,
                error,
            }),
        }
    }
}
