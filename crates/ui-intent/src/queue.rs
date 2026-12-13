use std::sync::{Arc, Mutex, mpsc};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Intent;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HostInstance(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub struct StampedIntent {
    pub host: HostInstance,
    pub sequence: u64,
    pub intent: Intent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PostError {
    #[error("the intent queue has closed")]
    Closed,
    #[error("the intent queue has exhausted its sequence numbers")]
    SequenceExhausted,
}

struct Producer {
    last_sequence: u64,
    sender: mpsc::Sender<StampedIntent>,
}

#[derive(Clone)]
pub struct IntentSink {
    host: HostInstance,
    producer: Arc<Mutex<Producer>>,
}

impl IntentSink {
    /// Create a producer for another presentation instance on this queue.
    pub fn for_host(&self, host: HostInstance) -> Self {
        Self { host, producer: Arc::clone(&self.producer) }
    }

    pub fn post(&self, intent: Intent) -> Result<(), PostError> {
        self.post_tracked(intent).map(|_| ())
    }

    /// Return the queue sequence used to find this input in the frame report.
    pub fn post_tracked(&self, intent: Intent) -> Result<u64, PostError> {
        // Assign and send under the same lock so a preempted producer can never
        // deliver a lower sequence number after a later post or frame boundary.
        let mut producer = self.producer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let sequence = producer.last_sequence.checked_add(1).ok_or(PostError::SequenceExhausted)?;
        producer.sender.send(StampedIntent { host: self.host, sequence, intent }).map_err(|_| PostError::Closed)?;
        producer.last_sequence = sequence;
        Ok(sequence)
    }
}

pub struct IntentQueue {
    receiver: mpsc::Receiver<StampedIntent>,
    producer: Arc<Mutex<Producer>>,
}

impl IntentQueue {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self { receiver, producer: Arc::new(Mutex::new(Producer { sender, last_sequence: 0 })) }
    }

    pub fn sink(&self, host: HostInstance) -> IntentSink {
        IntentSink { host, producer: Arc::clone(&self.producer) }
    }

    /// Take one finite batch in sequence order, even while other hosts are posting.
    pub fn drain(&mut self) -> Vec<StampedIntent> {
        let _boundary = self.producer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.receiver.try_iter().collect()
    }
}

impl Default for IntentQueue {
    fn default() -> Self {
        Self::new()
    }
}
