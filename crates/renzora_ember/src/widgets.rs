//! `renzora_ember` UI components — a reusable bevy_ui widget set used by the
//! editor and games. Each widget lives in its own submodule (a builder fn +
//! the systems that animate its interaction state). [`WidgetsPlugin`] registers
//! every interaction system; the `gallery_*` panels showcase the whole set.

use bevy::prelude::*;

// Shared helpers.
mod common;
mod tone;

// Form controls.
mod button;
mod checkbox;
mod dropdown;
mod font_picker;
mod form;
mod radio;
mod segmented;
mod slider;
mod stepper;
mod popup;
// Arrow keys, Enter and Escape for menus and dropdowns.
mod menu_nav;
mod text_input;
// Korean, Japanese and Chinese composition for the text inputs.
mod ime;
mod toggle;
mod toggle_switch;

// Inspector value editors.
mod asset_slot;
mod asset_tile;
mod color_picker;
// The heavy widgets (see ember's manifest) still compile with their feature
// off, so the code that names them keeps building; only their plugin is left
// out. Unused then, by design.
#[cfg_attr(not(feature = "color_picker"), allow(dead_code))]
mod colorpicker;
mod drag_value;
mod fader;
#[cfg_attr(not(feature = "gauge"), allow(dead_code))]
mod gauge;
mod knob;
mod property_row;
mod spin_slider;
mod tags_input;
mod vec3_edit;
mod xy_pad;

// Animation editors.
#[cfg_attr(not(feature = "curve_editor"), allow(dead_code))]
mod curve;
#[cfg_attr(not(feature = "gradient_editor"), allow(dead_code))]
mod gradient;

// Themeable chrome shaders + images loaded from a theme folder (per surface).
mod theme_shader;
pub use theme_shader::{
    set_surface_image, set_surface_shader, shader_key, SurfaceSource, ThemeShaderSurface,
    ThemeSurface,
};

// Audio.
mod audio_player;
mod mixer;
mod vu_meter;
#[cfg_attr(not(feature = "waveform"), allow(dead_code))]
mod waveform;

// Typography.
mod typography;

// Feedback.
mod alert;
mod badge;
mod progress;
mod skeleton;
mod toast;

// Containers.
mod accordion;
mod accent;
mod card;
mod decor;
mod divider;
mod ellipsis;
mod tabs;

// Navigation.
mod breadcrumb;
mod list_group;
mod navbar;
mod pagination;

// Data display.
mod avatar;
mod chip;
pub mod clipboard;
mod file_image;
mod gpu_image;
mod web_image;
mod folder_picker;
mod grid;
mod image;
mod table;
mod tree;

// Forms (extra).
mod floating_label;
mod input_group;
mod range;
mod textarea;
mod validation;

// Overlays.
mod modal;
mod popover;
mod tooltip;

// Menus / interaction / utilities.
#[cfg_attr(not(feature = "chart"), allow(dead_code))]
mod chart;
#[cfg_attr(not(feature = "code_editor"), allow(dead_code, unused_imports))]
mod code_editor;
mod collapsible;
mod context_menu;
mod drag_window;
mod hamburger;
mod icon_menu;
mod menu;
mod multi_select;
#[cfg_attr(not(feature = "node_graph"), allow(dead_code, unused_imports))]
mod node_graph;
mod overflow_row;
mod overflow_strip;
mod overlay;
mod language_picker;
mod ruler;
mod toolbar;
mod markdown;
mod rich_text;
mod scroll_area;
mod section;
mod search;
mod sortable;
mod spinner;
mod submenu;
mod scene;
#[cfg_attr(not(feature = "timeline"), allow(dead_code))]
mod timeline;
#[cfg_attr(not(feature = "timeline"), allow(dead_code))]
mod timeline_view;

// The gallery showcase panels.
mod gallery;

pub use common::*;
pub use tone::*;

pub use button::*;
pub use checkbox::*;
pub use dropdown::*;
pub use font_picker::*;
pub use form::*;
pub use radio::*;
pub use segmented::*;
pub use slider::*;
pub use stepper::*;
pub use text_input::*;
pub use ime::*;
pub use popup::*;
pub use toggle::*;
pub use toggle_switch::*;

pub use asset_slot::*;
pub use asset_tile::asset_tile;
pub use color_picker::*;
pub use colorpicker::*;
pub use drag_value::*;
pub use fader::*;
pub use gauge::*;
pub use knob::*;
pub use property_row::*;
pub use spin_slider::*;
pub use tags_input::*;
pub use vec3_edit::*;
pub use xy_pad::*;

pub use curve::*;
pub use gradient::*;

pub use audio_player::*;
// Explicit: `use bevy::prelude::*` above also carries an `AudioPlayer`, and a
// private glob beats a public one — leaving this implicit resolves
// `widgets::AudioPlayer` to bevy's (E0603). An explicit re-export shadows both globs.
pub use audio_player::AudioPlayer;
pub use mixer::*;
pub use vu_meter::*;
pub use waveform::*;

pub use typography::*;

pub use alert::*;
pub use badge::*;
pub use progress::*;
pub use skeleton::*;
pub use toast::*;

pub use accordion::*;
pub use accent::*;
pub use card::*;
pub use decor::*;
pub use divider::*;
pub use ellipsis::{ellipsize, EllipsisText};
pub use tabs::*;

pub use breadcrumb::*;
pub use list_group::*;
pub use navbar::*;
pub use pagination::*;

pub use avatar::*;
pub use chip::*;
pub use file_image::*;
pub use gpu_image::{add_gpu_image, GpuImageSizes};
pub use web_image::*;
pub use folder_picker::*;
pub use grid::*;
pub use image::*;
pub use table::*;
pub use tree::*;

pub use floating_label::*;
pub use input_group::*;
pub use range::*;
pub use textarea::*;
pub use validation::*;

pub use modal::*;
pub use popover::*;
pub use tooltip::*;

pub use chart::*;
pub use collapsible::collapsible;
pub use code_editor::*;
pub use context_menu::*;
pub use hamburger::*;
pub use icon_menu::icon_menu_button;
pub use multi_select::*;
pub use node_graph::*;
pub use markdown::*;
pub use rich_text::*;
pub use overflow_row::{arrange_row, arrange_row_items, pin_group, ArrangeKey, ArrangeOrder, ArrangeRow};
pub use ruler::{fmt_coord, nice_step, ruler_step};
pub use toolbar::{
    settings_check_row, settings_section, settings_separator, toolbar_bar, toolbar_group,
    toolbar_icon_button, toolbar_pill, toolbar_separator, ToolbarPill, TOOLBAR_BTN, TOOLBAR_ICON,
    TOOLBAR_INLINE_H, TOOLBAR_RADIUS,
};
pub use overflow_strip::{
    overflow_strip, overflow_strip_gap, OverflowBudget, OverflowEntry, OverflowKeep, OverflowStrip,
};
pub use overlay::*;
pub use language_picker::{language_overlay, LanguageOverlayTrigger};
pub use scroll_area::*;
pub use section::{
    section, section_with_header, section_with_header_icon_open, section_with_header_open,
    set_section_open, Section,
};
pub use drag_window::{drag_grip, DragHandle};
pub use search::*;
pub use sortable::*;
pub use spinner::*;
pub use submenu::{menu_submenu, menu_submenu_parts, menu_submenu_parts_sized, menu_submenu_styled};
// The scene front-end below takes the `EmberDropdown` name, so the widget's own
// state is reachable crate-wide under another one (`inspector_row` checks for it).
pub(crate) use dropdown::EmberDropdown as DropdownState;
pub use scene::{
    EmberButtonWidget, EmberCheckbox, EmberClip, EmberDropdown, EmberInput, EmberProgress,
    EmberSliderWidget, EmberTable, EmberTabs, EmberTimeline, EmberToggle, EmberTrack,
};
pub use timeline::*;
pub use timeline_view::{timeline_ticks, timeline_view, TimelineHandle, TimelineView, TlScrub, LANE_INSET};

pub use gallery::*;

/// Registers every widget interaction system.
pub struct WidgetsPlugin;

impl Plugin for WidgetsPlugin {
    fn build(&self, app: &mut App) {
        // Component front-ends for the builder widgets, so BSN and scenes can
        // name a widget rather than having to call a function.
        scene::register_types(app);
        menu_nav::plugin(app);
        app.init_resource::<popup::PointerOverOverlay>();
        app.init_resource::<drag_value::WheelOverDragValue>();
        app.init_resource::<drag_value::WheelGesture>();
        app.init_resource::<drag_value::DragValueConfig>();
        app.init_resource::<drag_value::AnyDragValueEditing>();
        app.init_resource::<file_image::FileImages>();
        app.init_resource::<web_image::WebImages>();
        app.init_resource::<gpu_image::GpuImageSizes>();
        // Before Bevy measures image nodes, so a GPU-only image is laid out at
        // its own size in the frame its node gets it.
        app.add_systems(
            PostUpdate,
            gpu_image::size_gpu_images.before(bevy::ui::UiSystems::Content),
        );
        app.init_resource::<markdown::MarkdownBaseUrl>();
        app.init_resource::<scroll_area::ScrollMemory>();
        app.init_resource::<scroll_area::DraggedThumb>();
        app.init_resource::<scroll_area::ScrollbarBusy>();
        app.init_resource::<scroll_area::ScrollConfig>();
        app.init_resource::<folder_picker::FolderPick>();
        app.init_resource::<folder_picker::FolderPickCollapsed>();
        app.init_resource::<toast::ToastQueue>();
        app.init_resource::<toast::ToastStack>();
        // On their own: the main widget tuple is at Bevy's 20-system limit.
        app.add_systems(Update, (toast::drain_toasts, toast::toast_clicks));
        // Unordered against `overlay_dismiss` for the same reason the menu
        // openers are (see the note on `screen_menu_dismiss` below): an
        // ordering would flush the new overlay into the world while the
        // opening click is still `just_pressed`, and dismiss would close it on
        // the frame it appeared.
        app.add_systems(
            Update,
            (
                language_picker::language_overlay_open,
                language_picker::language_search_focus,
                language_picker::language_search_filter,
                language_picker::language_tile_pick,
            ),
        );
        app.init_resource::<overflow_row::RowDrag>();
        // Compute the "pointer is on a scrollbar" flag before any panel's Update
        // press-handlers read it. After `UiSystems::Focus` so cursor-over state is
        // fresh this frame.
        app.add_systems(
            bevy::app::PreUpdate,
            scroll_area::scrollbar_busy.after(bevy::ui::UiSystems::Focus),
        );
        // Enter-to-submit must set the simulated button press in PreUpdate (after
        // `UiSystems::Focus` derived this frame's real UiInteractions) so every
        // panel's Changed<UiInteraction> handler sees it during Update, whatever
        // its system order.
        app.add_systems(
            bevy::app::PreUpdate,
            form::form_enter_submit.after(bevy::ui::UiSystems::Focus),
        );
        // Straight after Bevy fills `ButtonInput`, ahead of everything that
        // reads it, so no handler ever sees a key the IME consumed as pressed.
        app.add_systems(
            bevy::app::PreUpdate,
            ime::release_ime_consumed_keys
                .after(bevy::input::InputSystems)
                .before(bevy::ui::UiSystems::Focus),
        );
        // An open inline folder rename owns Enter and Escape, and consumes them
        // (`clear_just_pressed`) so neither reaches the form above or the
        // overlay's Escape-to-close during Update. That only works from ahead of
        // both, which is why this sits in PreUpdate rather than with the other
        // folder-picker systems.
        app.add_systems(
            bevy::app::PreUpdate,
            folder_picker::folder_rename_keys
                .after(bevy::ui::UiSystems::Focus)
                .before(form::form_enter_submit),
        );
        // In Update, reading the layout the last frame computed: a shortened
        // string written here is laid out in this frame's PostUpdate.
        app.add_systems(Update, ellipsis::ellipsize_text);
        // Same timing as the ellipsis pass: it reads last frame's text layout.
        app.add_systems(Update, crate::inspector::fit_label_columns);
        // On their own: the main widget tuple is at Bevy's 20-system limit.
        app.add_systems(Update, (search::search_footer_update, search::search_resize));
        app.add_systems(
            Update,
            (
                (
                    button::button_interact,
                    decor::gradient_button_interact,
                    toggle::toggle_interact,
                    slider::slider_drag,
                    slider::slider_apply,
                    checkbox::checkbox_interact,
                    checkbox::checkbox_apply,
                    radio::radio_interact,
                    segmented::segmented_interact,
                    segmented::segmented_apply,
                    stepper::stepper_interact,
                    dropdown::dropdown_toggle,
                    dropdown::dropdown_select,
                    dropdown::dropdown_apply,
                    dropdown::dropdown_dismiss,
                    dropdown::dropdown_option_hover,
                    dropdown::dropdown_box_hover,
                    // After dismiss so a press with a menu already open reaps
                    // the old menu first, then spawns the fresh one.
                    icon_menu::icon_menu_button_open
                        .after(popup::screen_menu_dismiss),
                    text_input::text_input_focus,
                    text_input::text_input_type,
                ),
                (
                    drag_value::drag_value_drag,
                    drag_value::drag_value_edit,
                    drag_value::drag_value_scroll.before(scroll_area::scroll_wheel),
                    // Nested to keep this tuple within Bevy's 20-system limit.
                    (
                        drag_value::drag_value_apply,
                        drag_value::track_drag_value_editing,
                    ),
                    toggle_switch::switch_interact,
                    toggle_switch::switch_apply,
                    popup::popup_toggle,
                    popup::popup_dismiss,
                    popup::popup_position,
                    color_picker::color_picker_sync,
                    // Nested for the 20-system tuple limit. The wheel pass
                    // raises the capture flag the field pass just wrote, so it
                    // must follow that pass and precede the scroll areas.
                    (
                        knob::knob_drag,
                        knob::knob_wheel
                            .after(drag_value::drag_value_scroll)
                            .before(scroll_area::scroll_wheel),
                    ),
                    fader::fader_drag,
                    fader::fader_apply,
                    xy_pad::xy_pad_drag,
                    accordion::accordion_toggle,
                    tabs::tab_select,
                    pagination::pagination_select,
                    list_group::list_select,
                    chip::chip_close,
                    tree::tree_toggle,
                ),
                (
                    range::range_drag,
                    tooltip::hover_tooltip_system,
                    modal::modal_toggle,
                    popup::screen_menu_clamp,
                    popup::menu_action_run,
                    // Deliberately unordered against the systems that *open*
                    // menus. Any `.before`/`.after` here makes bevy insert an
                    // `ApplyDeferred` ahead of it, which flushes every pending
                    // command — including a menu a panel just spawned for this
                    // very press — so dismiss would see the new menu while the
                    // opening click is still `just_pressed` and kill it on the
                    // frame it appeared. (`screen_menu_dismiss` also skips
                    // freshly spawned menus, but don't rely on that alone.)
                    popup::screen_menu_dismiss,
                    submenu::submenu_reveal,
                    popup::update_pointer_over_overlay,
                    popup::tag_popup_panels,
                    overlay::overlay_dismiss,
                    search::search_list_focus,
                    search::search_list_visibility,
                    search::search_list_select,
                    search::search_cat_toggle,
                    search::search_sidebar_jump,
                    search::search_section_slide,
                    search::search_scroll_spy,
                    search::search_sidebar_paint,
                    search::search_list_enter,
                ),
                (
                    spinner::spinner_anim,
                    progress::progress_indeterminate_anim,
                    scroll_area::scroll_wheel,
                    scroll_area::scroll_arrow_keys,
                    scroll_area::scroll_middle_drag,
                    scroll_area::scroll_restore.before(scroll_area::scroll_update),
                    scroll_area::scroll_update,
                    scroll_area::scroll_persist.after(scroll_area::scroll_update),
                    scroll_area::scroll_thumb_drag,
                    multi_select::multi_select_toggle,
                    menu::menu_hover,
                    menu::submenu_hover,
                    menu::menu_item_close,
                    hamburger::hamburger_toggle,
                    context_menu::context_menu_open,
                    sortable::sortable_drag,
                    text_input::caret_blink,
                    text_input::text_input_highlight,
                    text_input::text_input_measure,
                    text_input::text_input_caret_pos,
                ),
                (
                    spin_slider::spin_drag,
                    spin_slider::spin_apply.after(spin_slider::spin_drag),
                    tags_input::tags_commit,
                    vu_meter::vu_animate,
                    mixer::mixer_toggle,
                    mixer::mixer_button_apply,
                    knob::knob_apply,
                    audio_player::audio_player_play_click,
                    audio_player::audio_player_scrub,
                    audio_player::audio_player_apply,
                    folder_picker::folder_pick_click,
                    folder_picker::folder_new_click,
                    folder_picker::folder_pick_caret_click,
                    // After the keyed lists that fill these strips: a row built
                    // this frame must be folded (or not) before the layout that
                    // would otherwise draw it in a strip it doesn't fit in.
                    overflow_strip::overflow_fit.after(crate::reactive::run_keyed_lists),
                    overflow_strip::overflow_more_click,
                    overflow_strip::overflow_menu_row_input,
                    overflow_row::arrange_drag,
                    overflow_row::arrange_highlight,
                    overflow_row::arrange_apply_order,
                    // Reads last frame's measured size, which is what makes it
                    // safe to run here rather than after layout: hiding a grip
                    // cannot change the width of the group beside it, so there
                    // is nothing for the next frame to disagree with.
                    overflow_row::hide_empty_group_grips,
                ),
            ),
        );
        app.init_resource::<text_input::InputContextMenu>();
        app.init_resource::<ime::ImeComposition>();
        app.add_systems(
            Update,
            (
                // After focus, so a click that moves focus mid-composition
                // abandons it before the next IME message is applied.
                ime::ime_focus_sync
                    .after(text_input::text_input_focus)
                    .before(text_input::text_input_type),
                ime::ime_position_sync,
                // After both redraws of the value, which know nothing of the
                // preedit and would otherwise wipe it off the screen.
                ime::ime_display
                    .after(text_input::text_input_type)
                    .after(text_input::text_input_sync),
            ),
        );
        app.add_systems(
            Update,
            (
                accent::hover_tint,
                accent::pulse_dots,
                crate::cursor_icon::auto_pointer_cursor,
                text_input::text_input_context_open,
                text_input::text_input_context_clicks,
                // After focus so the press frame anchors at the caret that click
                // just placed.
                text_input::text_input_drag_select.after(text_input::text_input_focus),
                text_input::text_input_selection_pos,
                // Before `text_input_sync`, so a model-driven value change is
                // redrawn in the same frame rather than the next one.
                text_input::text_input_bound_sync.before(text_input::text_input_sync),
                text_input::text_input_sync,
                // After the number field's typing pass, so a digit typed in the
                // same frame as Tab lands in the field being left, not the next.
                form::form_tab_focus.after(drag_value::drag_value_edit),
                drag_window::drag_handle_move,
            ),
        );
        // Downloaded images: ask for whatever is on screen, register what
        // finished, then let the markdown widget swap its placeholders for the
        // textures that just landed. Chained so an image is never one frame
        // later than it needs to be.
        app.add_systems(
            Update,
            (
                web_image::request_web_images,
                web_image::poll_web_images,
                markdown::markdown_images_sync,
            )
                .chain(),
        );
        // Markdown widget: open clicked links in the browser.
        app.add_systems(Update, markdown::markdown_link_click);
        // On-disk thumbnails: ask for whatever is on screen, then register what
        // finished decoding. `request` before `poll` so a tile spawned this frame
        // is in flight by the next one.
        app.add_systems(
            Update,
            (file_image::request_file_images, file_image::poll_file_images).chain(),
        );
        // The heavy widgets each sit behind a feature of their own (see the
        // crate manifest): their plugin is where their material pipeline is.
        #[cfg(feature = "node_graph")]
        app.add_plugins(node_graph::NodeGraphPlugin);
        app.add_plugins(collapsible::CollapsiblePlugin);
        app.add_plugins(section::SectionPlugin);
        #[cfg(feature = "timeline")]
        app.add_plugins((timeline::TimelinePlugin, timeline_view::TimelineViewPlugin));
        #[cfg(feature = "code_editor")]
        app.add_plugins(code_editor::CodeEditorPlugin);
        app.add_plugins(asset_slot::DndPlugin);
        #[cfg(feature = "color_picker")]
        app.add_plugins(colorpicker::ColorPickerPlugin);
        #[cfg(feature = "curve_editor")]
        app.add_plugins(curve::CurveEditorPlugin);
        #[cfg(feature = "gradient_editor")]
        app.add_plugins(gradient::GradientEditorPlugin);
        // The editor chrome's shaders (top bar, doc tabs, status bar, panels):
        // five UI materials, about 0.9 MiB of pipeline code in a lean build,
        // drawing surfaces a game never has. The surface types stay compiled,
        // because the dock names them; without the plugin nothing renders them.
        #[cfg(feature = "editor_tools")]
        app.add_plugins(theme_shader::ThemeShaderPlugin);
        // gauge / chart / waveform are ALSO added by the markup runtime
        // (`markup::vector::plugin`, via `MarkupPlugin`), which runs first.
        // bevy panics on a duplicate plugin TYPE at the `add_plugins` call
        // (before `build()`), so guard each here — whichever path runs first
        // installs it, the other skips.
        #[cfg(feature = "gauge")]
        if !app.is_plugin_added::<gauge::GaugePlugin>() {
            app.add_plugins(gauge::GaugePlugin);
        }
        #[cfg(feature = "chart")]
        if !app.is_plugin_added::<chart::ChartPlugin>() {
            app.add_plugins(chart::ChartPlugin);
        }
        #[cfg(feature = "waveform")]
        if !app.is_plugin_added::<waveform::WaveformPlugin>() {
            app.add_plugins(waveform::WaveformPlugin);
        }
    }
}
