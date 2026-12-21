//! The machine's monitors, each a tab of its own:
//!
//! - [`proc`]: every process, as a tree or a sorted list, with the actions of
//!   a task manager, and any one of them looked into.
//! - [`sys`]: the machine as a whole: processor load per core, memory and
//!   swap, network and disk traffic, GPUs, and disks.
//! - [`ports`]: every socket and the process holding it.
//! - [`startup`]: what starts on its own at boot or login.
//!
//! What only they use:
//!
//! - `gpu`: asking `nvidia-smi` about the GPU.
//! - `header`: the header every System page draws.
//! - `net`: listing the sockets, for Ports and a process's details.
//! - `run`: running a program for the text it prints.
//! - `table`: the cells every list monitor draws.
//! - `units`: how a size and a percentage are worded.

mod filter;
mod gpu;
mod header;
mod net;
pub mod ports;
pub mod proc;
mod run;
pub mod startup;
pub mod sys;
mod table;
mod units;

use std::sync::atomic::AtomicBool;

use winter_model::built_in::{BuiltIn, OpenCommand, Registrar, TabKind};
use winter_model::editor::{JobReply, JobRequest, Page};
use winter_model::monitor::{MonitorAnswer, MonitorQuery};

// ========================================================================
// Data Structures
// ========================================================================

/// The monitors as a tool Winter builds in and may switch off.
pub struct Monitor;

// ========================================================================
// Monitor
// ========================================================================

impl BuiltIn for Monitor {
    fn id(&self) -> &'static str {
        "monitor"
    }

    fn register(&self, registrar: &mut Registrar) {
        let tabs = [
            TabKind {
                build: || boxed(proc::ProcEditor::new()),
                icon: "tabs/process-monitor",
                key_tables: proc::KEY_TABLES,
                name: "proc",
                title: "Process Monitor",
            },
            TabKind {
                build: || boxed(sys::SysEditor::new()),
                icon: "tabs/resource-monitor",
                key_tables: sys::KEY_TABLES,
                name: "sys",
                title: "Resource Monitor",
            },
            TabKind {
                build: || boxed(ports::PortsEditor::new()),
                icon: "tabs/ports",
                key_tables: ports::KEY_TABLES,
                name: "ports",
                title: "Port Monitor",
            },
            TabKind {
                build: || boxed(startup::StartupEditor::new()),
                icon: "tabs/startup",
                key_tables: startup::KEY_TABLES,
                name: "startup",
                title: "Startup Programs",
            },
        ];
        let commands = [
            ("process_monitor", "proc", "System: Process Monitor"),
            ("system_monitor", "sys", "System: Resource Monitor"),
            ("ports_monitor", "ports", "System: Port Monitor"),
            ("startup_programs", "startup", "System: Startup Programs"),
        ];
        tabs.into_iter().for_each(|tab| registrar.tab(tab));
        for (id, opens, title) in commands {
            registrar.command(OpenCommand { id, opens, title });
        }
        registrar.jobs(run_job);
    }
}

// ========================================================================
// Functions
// ========================================================================

/// `page`, boxed as the window holds it.
fn boxed(page: impl Page + 'static) -> Box<dyn Page> {
    Box::new(page)
}

/// Run the monitors' work `request` asks for, off the event loop; `None`
/// for work of another tool's.
fn run_job(request: &JobRequest, cancel: &AtomicBool) -> Option<JobReply> {
    match request {
        JobRequest::Monitor(query) => Some(JobReply::Monitor(answer(query))),
        JobRequest::Processes => Some(JobReply::Processes(proc::collect::collect(cancel))),
        JobRequest::System => Some(JobReply::System(sys::collect::collect())),
        JobRequest::Command(_)
        | JobRequest::DirSize(_)
        | JobRequest::FileOps(_)
        | JobRequest::ReadFiles(_)
        | JobRequest::Search(_) => None,
    }
}

/// Read what `query` asks for.
fn answer(query: &MonitorQuery) -> MonitorAnswer {
    match query {
        MonitorQuery::Details(pid) => MonitorAnswer::Details(proc::details::details(*pid)),
        MonitorQuery::Ports => MonitorAnswer::Ports(net::sockets()),
        MonitorQuery::Startup => MonitorAnswer::Startup(startup::collect::collect()),
    }
}
