//! One file per check. `build.rs` lists the files, so there is nothing to edit here.

include!(concat!(env!("OUT_DIR"), "/checks.rs"));
