// One optional clock per submitted turn, shared only with its inference worker.
use std::{
    cell::RefCell,
    sync::{Arc, OnceLock},
    time::Instant,
};
pub(crate) struct Turn {
    start: Instant,
    sent: OnceLock<()>,
    content: OnceLock<()>,
    tool: OnceLock<()>,
}
thread_local! {static TURN:RefCell<Option<Arc<Turn>>>=const {RefCell::new(None)};}
pub fn begin() {
    install(std::env::var_os("HANASAND_TRACE_LATENCY").map(|_| {
        Arc::new(Turn {
            start: Instant::now(),
            sent: OnceLock::new(),
            content: OnceLock::new(),
            tool: OnceLock::new(),
        })
    }));
}
pub fn current() -> Option<Arc<Turn>> {
    TURN.with_borrow(Clone::clone)
}
pub fn install(turn: Option<Arc<Turn>>) {
    TURN.set(turn)
}
pub fn mark(stage: &'static str) {
    TURN.with_borrow(|clock| {
        let Some(t) = clock else { return };
        let slot = match stage {
            "sent" => &t.sent,
            "content" => &t.content,
            "read" | "search" | "symbols" | "process" | "ssh_process" | "remote_start_received" => {
                &t.tool
            }
            _ => return,
        };
        if slot.set(()).is_ok() {
            eprintln!("HANASAND_LATENCY {stage} {}", t.start.elapsed().as_millis())
        }
    })
}
#[test]
fn excludes_planner() {
    let t = Arc::new(Turn {
        start: Instant::now(),
        sent: OnceLock::new(),
        content: OnceLock::new(),
        tool: OnceLock::new(),
    });
    install(Some(t.clone()));
    mark("team-plan");
    mark("content");
    assert!(t.tool.get().is_none());
    mark("read");
    assert!(t.tool.get().is_some());
    install(None)
}
