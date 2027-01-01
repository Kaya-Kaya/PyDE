//! Python language services and their GPUI adapters.
mod actions;
mod completions;
mod diagnostics;
mod docstring;
mod folding;
mod hover;
mod markdown;
pub(crate) mod notebook;
mod providers;
mod ruff;
mod signature;
mod syntax;
mod ty;

pub(crate) use actions::Actions;
#[cfg(test)]
pub(crate) use completions::replace_prefix;
pub(crate) use completions::{Completions, call_arguments, method_receiver};
pub(crate) use diagnostics::{DiagnosticStatus, collect as collect_diagnostics};
pub(crate) use docstring::documentation_markdown;
pub(crate) use hover::IdentifierHover;
pub(crate) use markdown::{Heading, heading_level, preview_blocks, preview_source, viewport_tree};
pub(crate) use ruff::format as format_python;
pub(crate) use signature::Signature;
pub(crate) use syntax::{highlighter, init as init_syntax, markdown_highlighter};
pub(crate) use ty::Ty;
