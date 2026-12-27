//! Workspace type scale, expressed in pixels at the default 16px theme base.
use gpui::{Rems, rems};

pub(super) const EDITOR: Rems = rems(13. / 16.);
pub(crate) const INTERFACE: Rems = rems(14. / 16.);
pub(crate) const SECONDARY: Rems = rems(12. / 16.);
