//! Script coroutines. A function that awaits becomes a `Task`; signals resume it synchronously.
use crate::object::{self, Obj};
use crate::variant::Variant;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

type Fut = Pin<Box<dyn Future<Output = Variant>>>;
pub struct Task {
    fut: RefCell<Option<Fut>>,
    result: RefCell<Option<Variant>>,
    owner: Obj,
    waiters: RefCell<Vec<Rc<Wait>>>,
}
/// One suspended `await`, filled in by whatever it is waiting for.
pub struct Wait {
    task: Rc<Task>,
    value: RefCell<Option<Variant>>,
    done: Cell<bool>,
}

thread_local!(static CURRENT: RefCell<Vec<Rc<Task>>> = const { RefCell::new(vec![]) });

impl Task {
    fn poll(self: &Rc<Self>) {
        if !self.owner.alive() {
            let f = self.fut.borrow_mut().take();
            drop(f);
            return;
        }
        let Some(mut f) = self.fut.borrow_mut().take() else { return };
        CURRENT.with(|c| c.borrow_mut().push(self.clone()));
        let r = f.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        CURRENT.with(|c| c.borrow_mut().pop());
        match r {
            Poll::Pending => *self.fut.borrow_mut() = Some(f),
            Poll::Ready(v) => {
                drop(f);
                *self.result.borrow_mut() = Some(v.clone());
                for w in self.waiters.take() {
                    w.wake(v.clone());
                }
            }
        }
    }
}
impl Wait {
    pub fn wake(&self, v: Variant) {
        if self.done.replace(true) {
            return;
        }
        *self.value.borrow_mut() = Some(v);
        self.task.poll();
    }
}

pub fn spawn(owner: &Obj, f: impl Future<Output = Variant> + 'static) -> Variant {
    let t = Rc::new(Task {
        fut: RefCell::new(Some(Box::pin(f))),
        result: RefCell::new(None),
        owner: owner.clone(),
        waiters: Default::default(),
    });
    t.poll();
    let r = t.result.borrow().clone();
    r.unwrap_or(Variant::Task(t))
}

struct Suspend(Option<Variant>, Option<Rc<Wait>>);
impl Future for Suspend {
    type Output = Variant;
    fn poll(mut self: Pin<&mut Self>, _: &mut Context) -> Poll<Variant> {
        if let Some(w) = &self.1 {
            return match w.value.borrow_mut().take() {
                Some(v) => Poll::Ready(v),
                None => Poll::Pending,
            };
        }
        let task = CURRENT.with(|c| c.borrow().last().cloned()).expect("await outside a coroutine");
        let w = Rc::new(Wait { task, value: RefCell::new(None), done: Cell::new(false) });
        match self.0.take() {
            Some(Variant::Signal(o, n)) => object::wait_signal(&o, n, w.clone()),
            Some(Variant::Task(t)) => t.waiters.borrow_mut().push(w.clone()),
            _ => unreachable!(),
        }
        self.1 = Some(w);
        Poll::Pending
    }
}
pub async fn awaitv(v: Variant) -> Variant {
    match v {
        Variant::Signal(ref o, _) if o.alive() => Suspend(Some(v), None).await,
        Variant::Task(ref t) => {
            let r = t.result.borrow().clone();
            match r {
                Some(r) => r,
                None => Suspend(Some(v), None).await,
            }
        }
        v => v,
    }
}
