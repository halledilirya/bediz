//! Tells when a device has finished the drawing it was given.

use std::cell::RefCell;

use windows::Win32::Foundation::{E_FAIL, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Dxgi::IDXGIDevice2;
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows::core::{Error, Owned, Result};

// A device that keeps refusing without ever signalling would otherwise gather events without end.
const MOST_OWED: usize = 8;

#[derive(Default)]
pub struct Drawn {
    events: RefCell<Events<Owned<HANDLE>>>,
}

impl Drawn {
    pub fn ask(&self, device: &IDXGIDevice2) -> Result<()> {
        self.ask_with(|event| unsafe { device.EnqueueSetEvent(event) })
    }

    fn ask_with(&self, enqueue: impl FnOnce(HANDLE) -> Result<()>) -> Result<()> {
        let mut events = self.events.borrow_mut();
        let event = events.take(
            |event| signalled(event, 0),
            || Ok(unsafe { Owned::new(CreateEventW(None, true, false, None)?) }),
        )?;
        if let Err(error) = unsafe { ResetEvent(*event) } {
            events.put_back(event);
            return Err(error);
        }
        let asked = enqueue(*event);
        events.requested(event, asked.is_ok());
        asked
    }

    pub fn within(&self, milliseconds: u32) -> bool {
        self.events
            .borrow_mut()
            .answer(|event| signalled(event, milliseconds))
    }
}

fn signalled(event: &Owned<HANDLE>, milliseconds: u32) -> bool {
    unsafe { WaitForSingleObject(**event, milliseconds) == WAIT_OBJECT_0 }
}

// A request that ran out still signals its event later, so that event waits until it has.
#[cfg_attr(test, derive(Clone))]
struct Events<Event> {
    free: Vec<Event>,
    owed: Vec<Event>,
    asked: Option<Event>,
}

impl<Event> Default for Events<Event> {
    fn default() -> Self {
        Self {
            free: Vec::new(),
            owed: Vec::new(),
            asked: None,
        }
    }
}

impl<Event> Events<Event> {
    fn take(
        &mut self,
        came: impl Fn(&Event) -> bool,
        make: impl FnOnce() -> Result<Event>,
    ) -> Result<Event> {
        self.owed.extend(self.asked.take());
        let (answered, owed): (Vec<Event>, Vec<Event>) = std::mem::take(&mut self.owed)
            .into_iter()
            .partition(|event| came(event));
        self.owed = owed;
        self.free.extend(answered);
        match self.free.pop() {
            Some(event) => Ok(event),
            None if self.owed.len() >= MOST_OWED => Err(Error::new(
                E_FAIL,
                "every event the device was given is still owed a signal",
            )),
            None => make(),
        }
    }

    fn put_back(&mut self, event: Event) {
        self.free.push(event);
    }

    // Microsoft does not say a refused request queues nothing, so its event is owed all the same.
    fn requested(&mut self, event: Event, accepted: bool) {
        if accepted {
            self.asked = Some(event);
        } else {
            self.owed.push(event);
        }
    }

    fn answer(&mut self, wait: impl FnOnce(&Event) -> bool) -> bool {
        let Some(event) = self.asked.take() else {
            return false;
        };
        let came = wait(&event);
        if came {
            self.free.push(event);
        } else {
            self.owed.push(event);
        }
        came
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use windows::Win32::Foundation::E_OUTOFMEMORY;
    use windows::Win32::System::Threading::SetEvent;

    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Step {
        Ask,
        AskRefusedSignallingLate,
        AskRefusedSilently,
        ResetFails,
        Finish,
        Wait,
    }

    const STEPS: [Step; 6] = [
        Step::Ask,
        Step::AskRefusedSignallingLate,
        Step::AskRefusedSilently,
        Step::ResetFails,
        Step::Finish,
        Step::Wait,
    ];
    const DEPTH: usize = 7;

    #[derive(Clone, Default)]
    struct World {
        events: Events<usize>,
        signalled: Vec<bool>,
        queued: VecDeque<(usize, Option<usize>)>,
        finished: Vec<bool>,
        waiting_for: Option<usize>,
    }

    impl World {
        fn after(&self, step: Step, path: &[Step]) -> Self {
            let mut world = self.clone();
            match step {
                Step::Ask
                | Step::AskRefusedSignallingLate
                | Step::AskRefusedSilently
                | Step::ResetFails => world.ask(step, path),
                Step::Finish => {
                    if let Some((event, request)) = world.queued.pop_front() {
                        world.signalled[event] = true;
                        if let Some(request) = request {
                            world.finished[request] = true;
                        }
                    }
                }
                Step::Wait => {
                    let signalled = world.signalled.clone();
                    let drawn = world.events.answer(|event| signalled[*event]);
                    if let Some(request) = world.waiting_for.take() {
                        assert!(!drawn || world.finished[request], "{path:?}");
                    } else {
                        assert!(!drawn, "{path:?}");
                    }
                }
            }
            world
        }

        fn ask(&mut self, step: Step, path: &[Step]) {
            let made = self.signalled.len();
            let signalled = self.signalled.clone();
            self.waiting_for = None;
            let Ok(event) = self.events.take(|event| signalled[*event], || Ok(made)) else {
                return;
            };
            if event == made {
                assert!(
                    self.signalled.iter().all(|signalled| !signalled),
                    "{path:?}"
                );
                self.signalled.push(false);
            }
            if step == Step::ResetFails {
                self.events.put_back(event);
                return;
            }
            self.signalled[event] = false;
            let accepted = step == Step::Ask;
            self.events.requested(event, accepted);
            let request = accepted.then(|| {
                self.finished.push(false);
                self.finished.len() - 1
            });
            if step != Step::AskRefusedSilently {
                self.queued.push_back((event, request));
            }
            self.waiting_for = request;
        }

        fn check(&self, path: &[Step]) {
            let mut held: Vec<usize> = self.events.free.clone();
            held.extend(&self.events.owed);
            held.extend(self.events.asked);
            held.sort_unstable();
            held.dedup();
            let all = self.events.free.len()
                + self.events.owed.len()
                + usize::from(self.events.asked.is_some());
            assert_eq!(held.len(), all, "{path:?}");
            assert_eq!(all, self.signalled.len(), "{path:?}");
            for event in &self.events.free {
                assert!(
                    self.queued.iter().all(|(queued, _)| queued != event),
                    "{path:?}"
                );
            }
        }
    }

    fn explore(world: &World, path: &mut Vec<Step>) {
        if path.len() == DEPTH {
            return;
        }
        for step in STEPS {
            path.push(step);
            let next = world.after(step, path);
            next.check(path);
            explore(&next, path);
            path.pop();
        }
    }

    #[test]
    fn a_wait_ends_drawn_only_once_its_own_request_is_finished() {
        explore(&World::default(), &mut Vec::new());
    }

    #[test]
    fn requests_that_never_signal_hold_only_so_many_events() {
        let drawn = Drawn::default();
        let mut refused = 0;
        for _ in 0..MOST_OWED * 3 {
            let asked = drawn.ask_with(|_| {
                refused += 1;
                Err(Error::from(E_OUTOFMEMORY))
            });
            assert!(asked.is_err());
        }
        assert_eq!(refused, MOST_OWED);
        assert_eq!(drawn.events.borrow().owed.len(), MOST_OWED);
        let first = *drawn.events.borrow().owed[0];
        unsafe { SetEvent(first) }.unwrap();
        drawn.ask_with(|_| Ok(())).unwrap();
        assert_eq!(*drawn.events.borrow().asked.as_deref().unwrap(), first);
        assert_eq!(drawn.events.borrow().owed.len(), MOST_OWED - 1);
    }

    #[test]
    fn an_event_used_again_waits_for_its_new_signal() {
        let drawn = Drawn::default();
        drawn.ask_with(|event| unsafe { SetEvent(event) }).unwrap();
        assert!(drawn.within(0));
        drawn.ask_with(|_| Ok(())).unwrap();
        assert!(!drawn.within(0));
    }

    #[test]
    fn a_signal_that_comes_after_its_wait_ran_out_does_not_end_the_next_wait() {
        let drawn = Drawn::default();
        let mut late = None;
        drawn
            .ask_with(|event| {
                late = Some(event);
                Ok(())
            })
            .unwrap();
        assert!(!drawn.within(0));
        drawn.ask_with(|_| Ok(())).unwrap();
        unsafe { SetEvent(late.unwrap()) }.unwrap();
        assert!(!drawn.within(0));
    }

    #[test]
    fn a_refused_request_that_signals_late_does_not_end_the_next_wait() {
        let drawn = Drawn::default();
        let mut late = None;
        let refused = drawn.ask_with(|event| {
            late = Some(event);
            Err(Error::from(E_OUTOFMEMORY))
        });
        assert!(refused.is_err());
        drawn.ask_with(|_| Ok(())).unwrap();
        unsafe { SetEvent(late.unwrap()) }.unwrap();
        assert!(!drawn.within(0));
    }

    #[test]
    fn a_late_signal_does_not_end_the_next_wait_in_the_model() {
        let mut world = World::default();
        let path = [Step::Ask, Step::Wait, Step::Ask, Step::Finish, Step::Wait];
        for (index, step) in path.into_iter().enumerate() {
            world = world.after(step, &path[..=index]);
        }
        assert_eq!(world.signalled.len(), 2);
        assert!(world.finished[0] && !world.finished[1]);
        assert_eq!(world.events.owed, [0, 1]);
    }
}
