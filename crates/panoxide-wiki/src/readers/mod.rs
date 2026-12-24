//! Readers, one module per format.

mod asciidoc;
mod common;
mod creole;
mod djot;
mod dokuwiki;
mod haddock;
mod jira;
mod mediawiki;
mod muse;
mod t2t;
mod textile;
mod tikiwiki;
mod twiki;
mod vimwiki;

pub use asciidoc::read_asciidoc;
pub use creole::read_creole;
pub use djot::read_djot;
pub use dokuwiki::read_dokuwiki;
pub use haddock::read_haddock;
pub use jira::read_jira;
pub use mediawiki::read_mediawiki;
pub use muse::read_muse;
pub use t2t::read_t2t;
pub use textile::read_textile;
pub use tikiwiki::read_tikiwiki;
pub use twiki::read_twiki;
pub use vimwiki::read_vimwiki;
