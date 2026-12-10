//! Reading `.html` UI markup into a typed tree.
//!
//! [`parse_template`] turns a template's bytes into an [`HtmlTemplate`]: a tree
//! of [`XNode`]s, each with its tag ([`NodeType`]), its compiled styles
//! ([`StyleAttr`]), the attributes that still need a template property to
//! compile ([`AttrTokens`]), and the byte span of every attribute ([`AttrSpan`])
//! so the editor can rewrite one value in the file without reformatting it.
//! [`LoaderPlugin`] makes `.html` files an asset of that type.
//!
//! Only the reading is here. Building UI entities from the tree is
//! `markup::loader`'s job, and there is no second runtime: this parser came from
//! a templating crate whose own builder, style transitions and bindings ember
//! replaced, and which was kept beside the engine for its parser alone until it
//! moved here.
//!
//! That crate is bevy_hui by Lorenz Mielke (<https://github.com/Lommix/bevy_hui>),
//! dual-licensed MIT or Apache-2.0. Its licence texts sit beside this module, as
//! the MIT licence asks of any copy of the code.

mod adaptor;
mod components;
mod data;
mod error;
mod load;
mod syntax;
mod util;
mod values;

pub use adaptor::{AssetLoadAdaptor, AssetServerAdaptor, LoadContextAdaptor};
pub use components::{
    AnimationDirection, Atlas, OnUiChange, OnUiEnter, OnUiExit, OnUiPress, OnUiSpawn, TemplateProperties,
};
pub use data::{
    Action, AttrSpan, AttrTokens, Attribute, FontReference, HtmlTemplate, NodeType, Span, StyleAttr, XNode,
};
pub use error::{ParseError, VerboseHtmlError};
pub use load::LoaderPlugin;
pub use syntax::parse_template;
