#![allow(clippy::unwrap_used, clippy::expect_used)]

mod cancel;
mod clean;
mod compressed;
mod described;
mod durable;
mod fake;
mod firsts;
mod flowing;
mod headless;
mod hedge;
mod hopeless;
mod hostile;
mod nested;
mod nested_names;
#[allow(dead_code)]
#[path = "../common/nzb.rs"]
mod nzb;
mod obfuscated;
mod outage;
mod pace;
#[allow(dead_code)]
#[path = "../common/par2.rs"]
mod par2;
mod par2_sets;
mod par2cmdline;
mod passwords;
#[allow(dead_code)]
#[path = "../common/post.rs"]
mod post;
#[allow(dead_code)]
#[path = "../common/rar.rs"]
mod rar;
mod recovery;
mod remove;
mod repair;
mod restart;
mod resume;
mod space;
mod staging;
mod startup;
mod support;
mod unpack;
