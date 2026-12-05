//! CPU-only ownership prototype for Penumbra prepared executor inputs.
//! The caller reserves the normal host work budget first and supplies it to
//! prepare. Prepared owns typed input and one reservation; transfer to a Run
//! keeps the same reservation, including if setup fails. Neither duplicates
//! preparation nor widens a request's admission.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub executor_instance: u64,
    pub scene_generation: u64,
    pub descriptor: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    WrongInput,
    Cancelled,
    Consumed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError<E> {
    Refused(Refusal),
    Setup(E),
}

pub struct Prepared<P, L> {
    // Rust drops fields by declaration order; resources precede reservation.
    payload: P,
    lease: L,
    identity: Identity,
}

pub struct Run<R, L> {
    resource: R,
    _lease: L,
}

impl<R, L> Run<R, L> {
    pub fn resource(&self) -> &R {
        &self.resource
    }

    pub fn resource_mut(&mut self) -> &mut R {
        &mut self.resource
    }
}

pub fn prepare<P, L, E>(
    identity: Identity,
    lease: L,
    build: impl FnOnce() -> Result<P, E>,
) -> Result<Prepared<P, L>, E> {
    let payload = build()?;
    Ok(Prepared {
        payload,
        lease,
        identity,
    })
}

/// Non-consuming on identity/cancellation refusal. At the real host, perform
/// this check under the same queue ownership that authorizes remove/take, then
/// recheck cancellation during setup exactly as existing executor does.
pub fn start<P, L, R, E>(
    slot: &mut Option<Prepared<P, L>>,
    identity: Identity,
    cancelled: bool,
    setup: impl FnOnce(P) -> Result<R, E>,
) -> Result<Run<R, L>, StartError<E>> {
    let pending = slot
        .as_ref()
        .ok_or(StartError::Refused(Refusal::Consumed))?;
    if pending.identity != identity {
        return Err(StartError::Refused(Refusal::WrongInput));
    }
    if cancelled {
        return Err(StartError::Refused(Refusal::Cancelled));
    }
    // setup owns (and may move into R) P while lease is still live here.
    // On setup failure, its stack/resources drop before the outer lease.
    let Prepared { payload, lease, .. } = slot.take().expect("checked above");
    let resource = setup(payload).map_err(StartError::Setup)?;
    Ok(Run {
        resource,
        _lease: lease,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    const ID: Identity = Identity {
        executor_instance: 17,
        scene_generation: 19,
        descriptor: [8; 32],
    };

    type Events = Rc<RefCell<Vec<&'static str>>>;
    struct Event(&'static str, Events);
    impl Drop for Event {
        fn drop(&mut self) {
            self.1.borrow_mut().push(self.0);
        }
    }

    #[test]
    fn uses_same_snapshot_and_never_reattempts_preparation() {
        let count = Cell::new(0);
        let mut slot = Some(
            prepare(ID, (), || {
                count.set(count.get() + 1);
                Ok::<_, ()>(Box::new([2_u32; 4]))
            })
            .unwrap(),
        );
        let addr = slot.as_ref().unwrap().payload.as_ptr();
        let mut run = start(&mut slot, ID, false, Ok::<_, ()>).unwrap();
        assert_eq!(count.get(), 1);
        assert_eq!(addr, run.resource().as_ptr());
        run.resource_mut()[2] = 5;
        assert_eq!(run.resource()[2], 5);
        assert!(matches!(
            start(&mut slot, ID, false, Ok::<_, ()>),
            Err(StartError::Refused(Refusal::Consumed))
        ));
    }

    #[test]
    fn wrong_owner_generation_descriptor_and_cancel_keep_the_lease_for_retirement() {
        let events: Events = Default::default();
        let mut slot = Some(
            prepare(ID, Event("lease", events.clone()), || {
                Ok::<_, ()>(Event("payload", events.clone()))
            })
            .unwrap(),
        );
        for other in [
            Identity {
                executor_instance: 1,
                ..ID
            },
            Identity {
                scene_generation: 2,
                ..ID
            },
            Identity {
                descriptor: [9; 32],
                ..ID
            },
        ] {
            assert!(matches!(
                start(&mut slot, other, false, Ok::<_, ()>),
                Err(StartError::Refused(Refusal::WrongInput))
            ));
        }
        assert!(matches!(
            start(&mut slot, ID, true, Ok::<_, ()>),
            Err(StartError::Refused(Refusal::Cancelled))
        ));
        assert!(events.borrow().is_empty());
        drop(slot);
        assert_eq!(&*events.borrow(), &["payload", "lease"]);
    }

    #[test]
    fn setup_and_build_failures_release_partial_allocations_before_lease() {
        let events: Events = Default::default();
        assert!(matches!(
            prepare(ID, Event("lease", events.clone()), || {
                let _working = Event("partial", events.clone());
                Err::<Event, _>("closed mesh")
            }),
            Err("closed mesh")
        ));
        assert_eq!(&*events.borrow(), &["partial", "lease"]);
        events.borrow_mut().clear();
        let mut slot = Some(
            prepare(ID, Event("lease", events.clone()), || {
                Ok::<_, ()>(Event("payload", events.clone()))
            })
            .unwrap(),
        );
        assert!(matches!(
            start(&mut slot, ID, false, |_payload| {
                let _working = Event("partial", events.clone());
                Err::<Event, _>("allocation")
            }),
            Err(StartError::Setup("allocation"))
        ));
        assert!(slot.is_none());
        assert_eq!(&*events.borrow(), &["partial", "payload", "lease"]);
    }

    #[test]
    fn completed_or_cancelled_run_drops_resources_before_transferred_lease() {
        let events: Events = Default::default();
        let mut slot = Some(
            prepare(ID, Event("lease", events.clone()), || {
                Ok::<_, ()>(Event("payload", events.clone()))
            })
            .unwrap(),
        );
        let run = start(&mut slot, ID, false, |payload| {
            Ok::<_, ()>((Event("gpu run", events.clone()), payload))
        })
        .unwrap();
        drop(slot);
        assert!(events.borrow().is_empty());
        // Real executor calls drop only after completion/cancel drainage.
        drop(run);
        assert_eq!(&*events.borrow(), &["gpu run", "payload", "lease"]);
    }
}
