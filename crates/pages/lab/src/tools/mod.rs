//! Every Lab tool, in list order. Each module owns one sub-item of the Lab page.
pub mod overview;
pub mod queue;
pub mod build;
pub mod fullsize;
pub mod datasets;
pub mod filter;
pub mod finetune;
pub mod best;
pub mod parents;
pub mod forge;
pub mod senses;
pub mod console;
pub mod rent;
pub mod protocol;
pub mod steps;
pub mod evals;
pub mod judge;
pub mod ladder;
pub mod dials;
pub mod fit;
pub mod context;
pub mod turbo;
pub mod peek;
pub mod watch;
pub mod maps;
pub mod usage;
pub mod learn;
pub mod lessons;
pub mod diffusion;
pub mod guard;
pub mod sort;
pub mod improve;

use crate::kit::Tool;

pub fn all() -> Vec<Box<dyn Tool>> {
    vec![
        Box::new(overview::Overview::default()),
        Box::new(queue::Queue::default()),
        Box::new(build::Build::default()),
        Box::new(fullsize::FullSize::default()),
        Box::new(datasets::Datasets::default()),
        Box::new(sort::Sort::default()),
        Box::new(improve::Improve::default()),
        Box::new(filter::Filter::default()),
        Box::new(finetune::Finetune::default()),
        Box::new(best::Best::default()),
        Box::new(parents::Parents::default()),
        Box::new(forge::Forge::default()),
        Box::new(senses::Senses::default()),
        Box::new(console::Console::default()),
        Box::new(rent::Rent::default()),
        Box::new(protocol::Protocol::default()),
        Box::new(steps::Steps::default()),
        Box::new(evals::Evals::default()),
        Box::new(judge::Judge::default()),
        Box::new(ladder::Ladder::default()),
        Box::new(dials::Dials::default()),
        Box::new(fit::Fit::default()),
        Box::new(context::Context::default()),
        Box::new(turbo::Turbo::default()),
        Box::new(peek::Peek::default()),
        Box::new(watch::Watch::default()),
        Box::new(maps::Maps::default()),
        Box::new(usage::Usage::default()),
        Box::new(learn::Learn::default()),
        Box::new(lessons::Lessons::default()),
        Box::new(diffusion::Diffusion::default()),
        Box::new(guard::Guard::default()),
    ]
}
