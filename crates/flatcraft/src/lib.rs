//! FlatCraft desktop app: the window, its workspaces and the command line.
//! `main.rs` only parses the arguments and starts what they ask for.

pub mod awake;
pub mod cli;
pub mod handwriting_model;
pub mod machine_list;
pub mod os_quit;
pub mod recovery_hook;
pub mod startup_error;
pub mod ui;
