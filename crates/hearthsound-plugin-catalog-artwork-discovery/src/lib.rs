//! The catalog, artwork and discovery provider world of the
//! `hearthsound:plugin@0.8.0` WIT package.
//!
//! A plugin that searches a catalog, names its cover images and suggests
//! similar music implements the guest traits generated in
//! [`catalog_artwork_discovery_provider`] and hands its type to the export
//! macro; plugins depend on `hearthsound-plugin`, which re-exports this module
//! as `hearthsound_plugin::catalog_artwork_discovery_provider` and the macro as
//! `hearthsound_plugin::export_catalog_artwork_discovery_provider!`.
//!
//! The world lives in its own crate on purpose: wit-bindgen exports the CABI
//! macro of an exported interface under a name derived from that interface, and
//! every provider world exports `lifecycle`, so two worlds cannot share a
//! crate.

/// The catalog, artwork and discovery provider world and its export macro.
///
/// The world is the catalog provider world plus `artwork` and `discovery`
/// exports, so the generated module tree contains the guest traits a plugin
/// implements under
/// `exports::hearthsound::plugin::{catalog, artwork, discovery, lifecycle}`,
/// plus the `export_catalog_artwork_discovery_provider` macro that wires a type
/// implementing them into the component's exports.
///
/// The world's `use`d types and host imports are remapped to
/// `hearthsound-plugin-bindings`, so the records in `hearthsound_plugin::types`
/// are the same Rust types the guest traits take and return.
#[allow(missing_docs, unsafe_code, clippy::all)]
pub mod catalog_artwork_discovery_provider {
    wit_bindgen::generate!({
        path: "../../wit",
        inline: "
            package hearthsound:sdk@0.8.0;
            world catalog-artwork-discovery-provider {
                include hearthsound:plugin/catalog-provider@0.8.0;
                export hearthsound:plugin/artwork@0.8.0;
                export hearthsound:plugin/discovery@0.8.0;
            }
        ",
        world: "hearthsound:sdk/catalog-artwork-discovery-provider",
        with: {
            "hearthsound:plugin/types@0.8.0": hearthsound_plugin_bindings::types,
            "hearthsound:plugin/host-log@0.8.0": hearthsound_plugin_bindings::host::log,
            "hearthsound:plugin/host-http@0.8.0": hearthsound_plugin_bindings::host::http,
            "hearthsound:plugin/host-kv@0.8.0": hearthsound_plugin_bindings::host::kv,
            "hearthsound:plugin/host-config@0.8.0": hearthsound_plugin_bindings::host::config,
        },
        generate_all,
        pub_export_macro: true,
        export_macro_name: "export_catalog_artwork_discovery_provider",
        default_bindings_module: "hearthsound_plugin::catalog_artwork_discovery_provider",
    });
}
