//! Default theme implementations

use super::*;

impl Theme {
    /// Create the default dark theme (slate neutrals, one blue accent). Its
    /// colors are the `Default` impls in `lib.rs`, mirrored by ember's fallback
    /// palette constants.
    pub fn dark() -> Self {
        Self {
            meta: ThemeMeta {
                name: "Dark".to_string(),
                author: "Renzora".to_string(),
                version: "1.0".to_string(),
            },
            semantic: SemanticColors::default(),
            surfaces: SurfaceColors::default(),
            text: TextColors::default(),
            widgets: WidgetColors::default(),
            panels: PanelColors::default(),
            categories: CategoryColors::default(),
            material: MaterialColors::default(),
            viewport: ViewportColors::default(),
            syntax: SyntaxColors::default(),
            effects: ThemeEffects::default(),
            fonts: ThemeFonts::default(),
            images: ThemeImages::default(),
        }
    }

    /// Create a light theme variant
    pub fn light() -> Self {
        Self {
            meta: ThemeMeta {
                name: "Light".to_string(),
                author: "Renzora".to_string(),
                version: "1.0".to_string(),
            },
            // "Paper": warm off-white like a notebook, with a clay accent,
            // picked from a set of prototypes. Two earlier slate versions
            // failed in opposite ways: surfaces between 226 and 254 read as one
            // white sheet with no edges, and the same palette dimmed by 30
            // levels read as one flat grey. What separates surfaces here is a
            // fixed order of steps, each one visible: the frame darkest, then
            // tab headers, then panels, then fields lightest, with a warm
            // border between them. Text is a dark brown-black, and muted labels
            // still pass contrast on every surface. Its first cut was about 20
            // levels lighter and still too bright beside the viewport; nothing
            // here is above 236.
            semantic: SemanticColors {
                accent: ThemeColor::new(184, 74, 38),
                success: ThemeColor::new(46, 125, 70),
                warning: ThemeColor::new(170, 104, 8),
                error: ThemeColor::new(190, 46, 40),
                selection: ThemeColor::new(222, 190, 172),
                selection_stroke: ThemeColor::new(184, 74, 38),
            },
            surfaces: SurfaceColors {
                window: ThemeColor::new(206, 198, 183),
                window_stroke: ThemeColor::new(184, 174, 156),
                panel: ThemeColor::new(224, 218, 206),
                popup: ThemeColor::new(236, 231, 221),
                overlay: ThemeColor::with_alpha(30, 22, 12, 90),
                faint: ThemeColor::new(214, 207, 193),
                // ember maps the panel tab headers to `extreme`: between the
                // chrome and the panel, so a header reads as part of its panel.
                extreme: ThemeColor::new(214, 207, 193),
            },
            text: TextColors {
                primary: ThemeColor::new(43, 38, 32),
                secondary: ThemeColor::new(62, 55, 46),
                muted: ThemeColor::new(90, 82, 68),
                heading: ThemeColor::new(33, 29, 24),
                disabled: ThemeColor::new(136, 126, 110),
                hyperlink: ThemeColor::new(160, 62, 30),
            },
            widgets: WidgetColors {
                noninteractive_bg: ThemeColor::new(218, 211, 198),
                noninteractive_fg: ThemeColor::new(70, 63, 54),
                inactive_bg: ThemeColor::new(236, 231, 221),
                inactive_fg: ThemeColor::new(52, 46, 39),
                hovered_bg: ThemeColor::new(208, 200, 185),
                hovered_fg: ThemeColor::new(43, 38, 32),
                active_bg: ThemeColor::new(184, 74, 38),
                active_fg: ThemeColor::new(255, 255, 255),
                border: ThemeColor::new(184, 174, 156),
                border_light: ThemeColor::new(198, 189, 173),
            },
            panels: PanelColors {
                tree_line: ThemeColor::new(190, 180, 162),
                drop_line: ThemeColor::new(184, 74, 38),
                drop_child_highlight: ThemeColor::with_alpha(184, 74, 38, 46),
                row_odd_bg: ThemeColor::with_alpha(60, 40, 10, 8),
                inspector_row_even: ThemeColor::new(224, 218, 206),
                inspector_row_odd: ThemeColor::new(218, 212, 199),
                category_frame_bg: ThemeColor::new(214, 207, 193),
                item_bg: ThemeColor::new(236, 231, 221),
                item_hover: ThemeColor::new(210, 201, 186),
                tab_active: ThemeColor::new(224, 218, 206),
                tab_inactive: ThemeColor::new(214, 207, 193),
                tab_hover: ThemeColor::new(205, 197, 182),
                close_hover: ThemeColor::new(196, 60, 50),
            },
            categories: CategoryColors {
                transform: CategoryStyle {
                    accent: ThemeColor::new(60, 140, 200),
                    header_bg: ThemeColor::new(202, 210, 214),
                },
                environment: CategoryStyle {
                    accent: ThemeColor::new(70, 150, 90),
                    header_bg: ThemeColor::new(204, 214, 196),
                },
                lighting: CategoryStyle {
                    accent: ThemeColor::new(200, 165, 60),
                    header_bg: ThemeColor::new(222, 208, 180),
                },
                camera: CategoryStyle {
                    accent: ThemeColor::new(140, 100, 180),
                    header_bg: ThemeColor::new(212, 202, 214),
                },
                scripting: CategoryStyle {
                    accent: ThemeColor::new(200, 120, 80),
                    header_bg: ThemeColor::new(222, 198, 180),
                },
                physics: CategoryStyle {
                    accent: ThemeColor::new(80, 160, 160),
                    header_bg: ThemeColor::new(198, 214, 206),
                },
                rendering: CategoryStyle {
                    accent: ThemeColor::new(60, 140, 200),
                    header_bg: ThemeColor::new(202, 210, 214),
                },
                audio: CategoryStyle {
                    accent: ThemeColor::new(70, 145, 70),
                    header_bg: ThemeColor::new(204, 214, 196),
                },
                ui: CategoryStyle {
                    accent: ThemeColor::new(150, 130, 200),
                    header_bg: ThemeColor::new(210, 202, 218),
                },
                effects: CategoryStyle {
                    accent: ThemeColor::new(210, 140, 180),
                    header_bg: ThemeColor::new(222, 198, 200),
                },
                post_process: CategoryStyle {
                    accent: ThemeColor::new(90, 170, 130),
                    header_bg: ThemeColor::new(198, 216, 202),
                },
                gameplay: CategoryStyle {
                    accent: ThemeColor::new(210, 110, 110),
                    header_bg: ThemeColor::new(222, 194, 186),
                },
                nodes_2d: CategoryStyle {
                    accent: ThemeColor::new(200, 100, 150),
                    header_bg: ThemeColor::new(222, 198, 200),
                },
                plugin: CategoryStyle {
                    accent: ThemeColor::new(140, 110, 140),
                    header_bg: ThemeColor::new(214, 202, 204),
                },
            },
            material: MaterialColors {
                canvas_bg: ThemeColor::new(218, 212, 200),
                grid_dot: ThemeColor::new(190, 180, 162),
                node_bg: ThemeColor::new(236, 231, 221),
                node_border: ThemeColor::new(184, 174, 156),
                node_selected_border: ThemeColor::new(184, 74, 38),
                connection: ThemeColor::new(106, 97, 82),
                connection_preview: ThemeColor::new(200, 150, 40),
                selection_rect_fill: ThemeColor::with_alpha(184, 74, 38, 30),
                selection_rect_stroke: ThemeColor::new(184, 74, 38),
            },
            viewport: ViewportColors {
                grid_line: ThemeColor::new(196, 188, 172),
                gizmo_x: ThemeColor::new(220, 60, 60),
                gizmo_y: ThemeColor::new(60, 200, 60),
                gizmo_z: ThemeColor::new(60, 60, 220),
                gizmo_selected: ThemeColor::new(220, 200, 0),
            },
            // A readable light code theme: near-black text on the light panel,
            // saturated-but-dark token hues so they stay legible on a pale
            // background (the dark theme's pastel tokens would wash out).
            syntax: SyntaxColors {
                normal: ThemeColor::new(43, 38, 32),
                keyword: ThemeColor::new(167, 41, 130),
                r#type: ThemeColor::new(141, 98, 26),
                function: ThemeColor::new(54, 96, 191),
                number: ThemeColor::new(155, 66, 46),
                string: ThemeColor::new(48, 128, 70),
                comment: ThemeColor::new(148, 138, 120),
                operator: ThemeColor::new(84, 76, 64),
                constant: ThemeColor::new(155, 66, 46),
                punctuation: ThemeColor::new(104, 96, 82),
                line_number: ThemeColor::new(180, 170, 152),
                line_number_active: ThemeColor::new(70, 63, 54),
                current_line: ThemeColor::with_alpha(60, 40, 10, 12),
                selection: ThemeColor::with_alpha(184, 74, 38, 50),
                cursor: ThemeColor::new(184, 74, 38),
                indent_guide: ThemeColor::with_alpha(60, 40, 10, 20),
                bracket_match: ThemeColor::with_alpha(184, 74, 38, 64),
                find_match: ThemeColor::with_alpha(220, 170, 40, 110),
            },
            effects: ThemeEffects::default(),
            fonts: ThemeFonts::default(),
            images: ThemeImages::default(),
        }
    }
}
