//! `renzora_ui` UI components — a reusable bevy_ui widget set used by the
//! editor and games. Each widget lives in its own submodule (a builder fn +
//! the systems that animate its interaction state). [`WidgetsPlugin`] registers
//! every interaction system; the `gallery_*` panels showcase the whole set.

use bevy::input::common_conditions::{input_just_pressed, input_just_released, input_pressed};
use bevy::input::mouse::MouseWheel;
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
pub(crate) mod colorpicker;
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
mod breakpoint;
mod collapse_row;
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
pub use breakpoint::WidthBreakpoint;
pub use collapse_row::{CollapseRow, CollapseSpacer, Collapsible};
pub use collapsible::collapsible;
pub use code_editor::*;
pub use context_menu::*;
pub use hamburger::*;
pub use icon_menu::icon_menu_button;
pub use multi_select::*;
pub use node_graph::*;
pub use markdown::*;
pub use rich_text::*;
pub use overflow_row::{arrange_row, arrange_row_items, ArrangeKey, ArrangeOrder, ArrangeRow};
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

/// Any part of a search list or menu: the gate for the search systems, which
/// otherwise run every frame over a widget that is usually not open.
type SearchWidgets = Or<(
    With<search::SearchInput>,
    With<search::SearchRow>,
    With<search::SearchFooter>,
    With<search::SearchSplit>,
    With<search::SearchMenuGrip>,
    With<search::SearchPane>,
)>;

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
        // `toast_clicks` is with the press handlers below. Draining has to keep
        // running while a toast is on screen: it times them out. With none
        // queued and none showing it has nothing to do.
        app.add_systems(Update, toast::drain_toasts.run_if(toast::toasts_pending));
        // Unordered against `overlay_dismiss` for the same reason the menu
        // openers are (see the note on `screen_menu_dismiss` below): an
        // ordering would flush the new overlay into the world while the
        // opening click is still `just_pressed`, and dismiss would close it on
        // the frame it appeared. The opener and the tile pick are with the
        // press handlers below.
        app.add_systems(
            Update,
            (
                language_picker::language_search_focus,
                language_picker::language_search_filter,
            )
                .run_if(any_with_component::<language_picker::LanguageOverlay>),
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
        // Gated on the two things it already checks for itself, a label laid
        // out again or a column added; eager, so both conditions' change ticks
        // move every frame and neither reports an old change twice.
        app.add_systems(
            Update,
            crate::inspector::fit_label_columns.run_if(
                any_match_filter::<(
                    With<crate::inspector::InspectorLabelText>,
                    Changed<bevy::text::TextLayoutInfo>,
                )>
                .or_eager(any_match_filter::<Added<crate::inspector::InspectorLabelCol>>),
            ),
        );
        app.add_systems(
            Update,
            (search::search_footer_update, search::search_resize).run_if(any_match_filter::<SearchWidgets>),
        );
        // Every widget system below is gated, in groups, on the one thing that
        // can give it work: its widget existing, or some widget's hover/press
        // state changing. On an idle editor frame almost none of them pass, and
        // a skipped group costs one condition check instead of a task launch per
        // system, which is most of what an idle editor frame used to spend.
        //
        // A group's condition is evaluated once per frame for the whole group.
        // `Changed` is safe as a gate because the condition and the systems both
        // see changes since their own last run, and a change the condition
        // misses (written later in the same frame) is still newer than the
        // condition's last run next frame, so nothing is lost.
        //
        // Left ungated on purpose: anything that resets a shared flag every
        // frame (`update_pointer_over_overlay`, `drag_value_scroll`; the
        // editing flag's tracker is gated only on what can move the flag, and
        // runs every frame while it is up), anything holding a `Local` drag or gesture that
        // must see the release even after its widget is gone (`sortable_drag`,
        // `knob_wheel`, `overflow_menu_row_input`, `text_input_focus`,
        // `text_input_drag_select`), and anything reading a keyboard message
        // stream (`text_input_type`, `drag_value_edit`): a gated reader resumes
        // on stale messages, so a shortcut that opens a search box would type its
        // own key into it.
        app.add_systems(
            Update,
            (
                (
                    // Pure press/hover handlers: each one's only query is
                    // filtered on `Changed<UiInteraction>`.
                    (
                        button::button_interact,
                        decor::gradient_button_interact,
                        toggle::toggle_interact,
                        checkbox::checkbox_interact,
                        radio::radio_interact,
                        segmented::segmented_interact,
                        stepper::stepper_interact,
                        dropdown::dropdown_toggle,
                        dropdown::dropdown_select,
                        // After dismiss so a press with a menu already open
                        // reaps the old menu first, then spawns the fresh one.
                        icon_menu::icon_menu_button_open
                            .after(popup::screen_menu_dismiss),
                        toggle_switch::switch_interact,
                        accordion::accordion_toggle,
                        tabs::tab_select,
                        pagination::pagination_select,
                        list_group::list_select,
                        chip::chip_close,
                        tree::tree_toggle,
                        modal::modal_toggle,
                        popup::menu_action_run,
                    ),
                    (
                        multi_select::multi_select_toggle,
                        menu::menu_hover,
                        menu::menu_item_close,
                        hamburger::hamburger_toggle,
                        mixer::mixer_toggle,
                        audio_player::audio_player_play_click,
                        folder_picker::folder_pick_click,
                        folder_picker::folder_new_click,
                        folder_picker::folder_pick_caret_click,
                        overflow_strip::overflow_more_click,
                        accent::hover_tint,
                        text_input::text_input_context_clicks,
                        markdown::markdown_link_click,
                        toast::toast_clicks,
                        language_picker::language_overlay_open,
                        language_picker::language_tile_pick,
                        search::search_cat_toggle,
                        search::search_sidebar_jump,
                        search::search_list_select,
                    ),
                )
                    .run_if(any_match_filter::<Changed<crate::UiInteraction>>),
                (
                    text_input::text_input_type,
                    text_input::text_input_focus,
                    drag_value::drag_value_drag,
                    drag_value::drag_value_edit,
                    drag_value::drag_value_scroll.before(scroll_area::scroll_wheel),
                    drag_value::track_drag_value_editing
                        .run_if(drag_value::drag_value_editing_may_change),
                    // The wheel pass raises the capture flag the field pass
                    // just wrote, so it must follow that pass and precede the
                    // scroll areas.
                    knob::knob_wheel
                        .after(drag_value::drag_value_scroll)
                        .before(scroll_area::scroll_wheel),
                    tooltip::hover_tooltip_system,
                    popup::update_pointer_over_overlay,
                    // Returns at once with no overlay open; its press and
                    // Escape triggers are only read on the frame they happen.
                    overlay::overlay_dismiss.run_if(any_with_component::<overlay::Overlay>),
                    sortable::sortable_drag,
                    overflow_strip::overflow_menu_row_input,
                    // Its drag lives in `RowDrag`, not a `Local`, so the gate
                    // sees a drag in flight and keeps it running to the release.
                    overflow_row::arrange_drag.run_if(overflow_row::row_drag_may_act),
                    overflow_row::arrange_highlight,
                    overflow_row::arrange_apply_order
                        .run_if(any_match_filter::<Changed<overflow_row::ArrangeOrder>>),
                ),
                (
                    // Bound-value appliers. Each one's only query is filtered
                    // on its own `Changed<Bound<_>>`, so it is gated on that
                    // filter rather than on the widget existing, which in the
                    // editor nearly always passes.
                    checkbox::checkbox_apply.run_if(any_match_filter::<(
                        With<checkbox::EmberCheckbox>,
                        Or<(Changed<crate::reactive::Bound<bool>>, Changed<checkbox::CheckboxPartial>)>,
                    )>),
                    segmented::segmented_apply.run_if(any_match_filter::<(
                        With<segmented::EmberSegmented>,
                        Changed<crate::reactive::Bound<usize>>,
                    )>),
                    dropdown::dropdown_apply.run_if(any_match_filter::<(
                        With<dropdown::EmberDropdown>,
                        Changed<crate::reactive::Bound<usize>>,
                    )>),
                    drag_value::drag_value_apply.run_if(any_match_filter::<(
                        With<drag_value::EmberDragValue>,
                        Changed<crate::reactive::Bound<f32>>,
                    )>),
                    (dropdown::dropdown_dismiss, dropdown::dropdown_box_hover)
                        .run_if(any_with_component::<dropdown::EmberDropdown>),
                    dropdown::dropdown_option_hover
                        .run_if(any_with_component::<dropdown::EmberDropdownOption>),
                    (popup::popup_toggle, popup::popup_dismiss, popup::popup_position, popup::tag_popup_panels)
                        .run_if(any_with_component::<popup::Popup>),
                    // Deliberately unordered against the systems that *open*
                    // menus. Any `.before`/`.after` here makes bevy insert an
                    // `ApplyDeferred` ahead of it, which flushes every pending
                    // command (including a menu a panel just spawned for this
                    // very press), so dismiss would see the new menu while the
                    // opening click is still `just_pressed` and kill it on the
                    // frame it appeared. (`screen_menu_dismiss` also skips
                    // freshly spawned menus, but don't rely on that alone.) A
                    // run condition adds no ordering, so the gate is safe; it
                    // also cannot see a menu spawned this frame, which is the
                    // behaviour wanted anyway.
                    (popup::screen_menu_clamp, popup::screen_menu_dismiss)
                        .run_if(any_with_component::<popup::ScreenMenu>),
                    submenu::submenu_reveal.run_if(any_with_component::<submenu::SubmenuRow>),
                    menu::submenu_hover.run_if(any_with_component::<menu::EmberSubmenu>),
                    context_menu::context_menu_open
                        .run_if(any_with_component::<context_menu::EmberContextTarget>),
                    (
                        search::search_list_focus,
                        search::search_list_visibility,
                        search::search_section_slide,
                        search::search_scroll_spy,
                        search::search_sidebar_paint,
                        search::search_list_enter,
                    )
                        .run_if(any_match_filter::<SearchWidgets>),
                    // After the keyed lists that fill these strips: a row built
                    // this frame must be folded (or not) before the layout that
                    // would otherwise draw it in a strip it doesn't fit in.
                    overflow_strip::overflow_fit
                        .after(crate::reactive::run_keyed_lists)
                        .run_if(any_with_component::<overflow_strip::OverflowStrip>),
                    // Reads last frame's measured size, which is what makes it
                    // safe to run here rather than after layout: hiding a grip
                    // cannot change the width of the group beside it, so there
                    // is nothing for the next frame to disagree with.
                    overflow_row::hide_empty_group_grips
                        .run_if(any_with_component::<overflow_row::RowHolder>),
                    // Same timing as the strip fold: last frame's layout in,
                    // this frame's layout out. Every frame while a row exists,
                    // since a live readout in it can change width on any frame.
                    collapse_row::collapse_fit
                        .after(crate::reactive::run_keyed_lists)
                        .run_if(any_with_component::<collapse_row::CollapseRow>),
                    breakpoint::width_breakpoints.run_if(any_match_filter::<(
                        With<breakpoint::WidthBreakpoint>,
                        Changed<bevy::ui::ComputedNode>,
                    )>),
                ),
                (
                    (
                        // Gated on exactly the message it reads, so it runs on
                        // every frame that has wheel turns and never resumes
                        // on stale ones.
                        scroll_area::scroll_wheel.run_if(on_message::<MouseWheel>),
                        // It returns unless one of the two arrows is held.
                        scroll_area::scroll_arrow_keys.run_if(
                            input_pressed(KeyCode::ArrowUp).or_else(input_pressed(KeyCode::ArrowDown)),
                        ),
                        // Its grab is a `Local`, but the only thing that clears
                        // it is the button being up, so running while the button
                        // is held and on the frame it comes up sees every end.
                        scroll_area::scroll_middle_drag.run_if(
                            input_pressed(MouseButton::Middle)
                                .or_else(input_just_released(MouseButton::Middle)),
                        ),
                        scroll_area::scroll_restore
                            .before(scroll_area::scroll_update)
                            .run_if(scroll_area::any_scroll_unrestored),
                        scroll_area::scroll_update,
                        scroll_area::scroll_persist.after(scroll_area::scroll_update),
                        scroll_area::scroll_thumb_drag,
                    ),
                    (
                        text_input::caret_blink.run_if(text_input::caret_needs_drive),
                        text_input::text_input_highlight,
                        text_input::text_input_measure,
                        // After the redraw that clamps the caret with change
                        // detection bypassed, so the gate below has already
                        // seen the change that caused the clamp.
                        text_input::text_input_caret_pos
                            .after(text_input::text_input_sync)
                            .run_if(text_input::text_input_view_changed),
                    )
                        .run_if(any_with_component::<text_input::EmberTextInput>),
                    slider::slider_drag.run_if(any_with_component::<slider::EmberSlider>),
                    slider::slider_apply.run_if(any_match_filter::<(
                        With<slider::EmberSlider>,
                        Changed<crate::reactive::Bound<f32>>,
                    )>),
                    toggle_switch::switch_apply.run_if(any_match_filter::<(
                        With<toggle_switch::EmberSwitch>,
                        Changed<crate::reactive::Bound<bool>>,
                    )>),
                    color_picker::color_picker_sync
                        .run_if(any_with_component::<color_picker::EmberColorPicker>),
                    (knob::knob_drag, knob::knob_apply).run_if(any_with_component::<knob::EmberKnob>),
                    (fader::fader_drag, fader::fader_apply)
                        .run_if(any_with_component::<fader::EmberFader>),
                    xy_pad::xy_pad_drag.run_if(any_with_component::<xy_pad::EmberXyPad>),
                    range::range_drag.run_if(any_with_component::<range::EmberRange>),
                    (spin_slider::spin_drag, spin_slider::spin_apply.after(spin_slider::spin_drag))
                        .run_if(any_with_component::<spin_slider::EmberSpin>),
                    spinner::spinner_anim.run_if(any_with_component::<spinner::EmberSpinnerDot>),
                    progress::progress_indeterminate_anim
                        .run_if(any_with_component::<progress::EmberIndeterminateFill>),
                    tags_input::tags_commit.run_if(any_with_component::<tags_input::TagsInput>),
                    vu_meter::vu_animate.run_if(any_with_component::<vu_meter::VuMeter>),
                    mixer::mixer_button_apply.run_if(any_with_component::<mixer::MixerButton>),
                    (audio_player::audio_player_scrub, audio_player::audio_player_apply)
                        .run_if(any_with_component::<audio_player::AudioPlayer>),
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
                // It places the IME window at the focused input's caret and
                // returns at once when no input has focus.
                ime::ime_position_sync.run_if(text_input::any_text_input_focused),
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
                accent::pulse_dots.run_if(any_with_component::<accent::PulseDot>),
                crate::cursor_icon::auto_pointer_cursor.run_if(any_match_filter::<(
                    With<crate::UiInteraction>,
                    Without<crate::cursor_icon::HoverCursor>,
                    Without<crate::cursor_icon::NoAutoCursor>,
                )>),
                // It returns unless the right button just went down.
                text_input::text_input_context_open.run_if(input_just_pressed(MouseButton::Right)),
                // After focus so the press frame anchors at the caret that click
                // just placed.
                text_input::text_input_drag_select.after(text_input::text_input_focus),
                // See `text_input_caret_pos` for the ordering.
                text_input::text_input_selection_pos
                    .after(text_input::text_input_sync)
                    .run_if(text_input::text_input_view_changed),
                // Before `text_input_sync`, so a model-driven value change is
                // redrawn in the same frame rather than the next one. The two
                // sides only disagree after one of them changed.
                text_input::text_input_bound_sync
                    .before(text_input::text_input_sync)
                    .run_if(any_match_filter::<(
                        With<text_input::EmberTextInput>,
                        With<crate::reactive::Bound<String>>,
                        Or<(Changed<text_input::EmberTextInput>, Changed<crate::reactive::Bound<String>>)>,
                    )>),
                text_input::text_input_sync
                    .run_if(any_match_filter::<Changed<text_input::EmberTextInput>>),
                // After the number field's typing pass, so a digit typed in the
                // same frame as Tab lands in the field being left, not the next.
                // It returns unless Tab just went down.
                form::form_tab_focus
                    .after(drag_value::drag_value_edit)
                    .run_if(input_just_pressed(KeyCode::Tab)),
                // The drag lives on the handle itself (`HandleDrag`), so with no
                // handle there is no drag to finish either.
                drag_window::drag_handle_move.run_if(any_with_component::<drag_window::DragHandle>),
            ),
        );
        // Downloaded images: ask for whatever is on screen, register what
        // finished, then let the markdown widget swap its placeholders for the
        // textures that just landed. Chained so an image is never one frame
        // later than it needs to be.
        app.add_systems(
            Update,
            (
                web_image::request_web_images.run_if(any_with_component::<web_image::WebImageWanted>),
                // Every download is in `in_flight` until its result is drained,
                // so with none in flight the channel is empty.
                web_image::poll_web_images.run_if(web_image::web_images_in_flight),
                markdown::markdown_images_sync.run_if(markdown::markdown_images_pending),
            )
                .chain(),
        );
        // On-disk thumbnails: ask for whatever is on screen, then register what
        // finished decoding. `request` before `poll` so a tile spawned this frame
        // is in flight by the next one.
        app.add_systems(
            Update,
            (
                file_image::request_file_images.run_if(any_with_component::<file_image::FileImageWanted>),
                // As with web images: nothing in flight, nothing to drain.
                file_image::poll_file_images.run_if(file_image::file_images_in_flight),
            )
                .chain(),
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
