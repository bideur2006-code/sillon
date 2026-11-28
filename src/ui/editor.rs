//! Éditeur des coupes : vue d'ensemble de la face, loupe sur la coupe choisie, aimant et clavier.

use super::i18n::Lang;
use super::theme::{self, Palette};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Modifiers, Rect, Sense, Shape, Stroke};
use sillon::reference::Anchor;

const COLUMNS: usize = 4000;
const OVERVIEW_HEIGHT: f32 = 92.0;
const LOUPE_HEIGHT: f32 = 150.0;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Overview,
    Loupe,
}

pub struct Editor {
    /// largeur de la loupe (s)
    span: f64,
    /// centre de la loupe (s)
    center: f64,
    dragging: Option<Drag>,
    snapped: bool,
    /// forme d'onde précalculée, et la face à laquelle elle correspond
    key: usize,
    overview: Vec<f32>,
    peak: f32,
}

impl Default for Editor {
    fn default() -> Self {
        Self { span: 15.0, center: 0.0, dragging: None, snapped: false, key: 0, overview: Vec::new(), peak: 1.0 }
    }
}

pub struct View<'a> {
    pub pcm: &'a [f32],
    pub sample_rate: f64,
    pub duration: f64,
    /// [début, coupe 1, …, coupe n-1, fin]
    pub points: &'a [f64],
    pub confident: &'a [bool],
    /// positions proposées par la détection
    pub auto: &'a [f64],
    /// positions des pistes (A1, A2…) : points.len() - 1 éléments
    pub labels: &'a [String],
    pub anchors: &'a [Option<Anchor>],
    pub candidates: &'a [f64],
    pub play_time: Option<f64>,
    /// identifie la face affichée
    pub key: usize,
}

pub enum Action {
    Move(usize, f64),
    Validate(usize),
    Play(f64, f64),
    Stop,
}

pub fn time(seconds: f64, decimals: usize) -> String {
    let factor = 10f64.powi(decimals as i32);
    let total = (seconds.max(0.0) * factor).round() / factor;
    let minutes = (total / 60.0).floor();
    let width = if decimals > 0 { 3 + decimals } else { 2 };
    format!("{minutes:.0}:{:0width$.decimals$}", total - minutes * 60.0)
}

fn peak_of(samples: &[f32], step: usize) -> f32 {
    samples.iter().step_by(step).fold(0.0, |m, v| m.max(v.abs()))
}

impl Editor {
    fn prepare(&mut self, view: &View) {
        if self.key == view.key && !self.overview.is_empty() {
            return;
        }
        self.key = view.key;
        let per = view.pcm.len() as f64 / COLUMNS as f64;
        let mut columns: Vec<f32> = (0..COLUMNS)
            .map(|c| {
                let a = (c as f64 * per) as usize;
                let b = (((c + 1) as f64 * per) as usize).min(view.pcm.len());
                peak_of(&view.pcm[a.min(b)..b], 4)
            })
            .collect();
        let peak = columns.iter().fold(1e-6f32, |m, &v| m.max(v));
        columns.iter_mut().for_each(|v| *v = (*v / peak).sqrt());
        self.overview = columns;
        self.peak = peak_of(view.pcm, 8).max(1e-6);
    }

    fn clamp(view: &View, i: usize, t: f64) -> f64 {
        let last = view.points.len() - 1;
        let low = if i == 0 { 0.0 } else { view.points[i - 1] + 0.3 };
        let high = if i == last { view.duration } else { view.points[i + 1] - 0.3 };
        t.max(low).min(high)
    }

    fn snap(&mut self, view: &View, t: f64, pixels_per_second: f64, free: bool) -> f64 {
        self.snapped = false;
        if free {
            return t;
        }
        let mut best = t;
        let mut distance = 8.0 / pixels_per_second;
        for &candidate in view.candidates {
            if (candidate - t).abs() < distance {
                distance = (candidate - t).abs();
                best = candidate;
                self.snapped = true;
            }
        }
        best
    }

    pub fn show(&mut self, ui: &mut egui::Ui, lang: Lang, view: &View, selected: &mut usize) -> Vec<Action> {
        let mut actions = Vec::new();
        if view.points.len() < 2 {
            return actions;
        }
        self.prepare(view);
        let p = theme::palette(ui);
        let last = view.points.len() - 1;
        *selected = (*selected).min(last);
        if self.dragging.is_none() {
            self.center = view.points[*selected];
        }
        let doubtful: Vec<usize> = (0..=last).filter(|&i| !view.confident[i]).collect();
        let playing = view.play_time.is_some();
        let listen = |i: usize| {
            if playing {
                return Action::Stop;
            }
            let at = view.points[i];
            if i == 0 {
                Action::Play(at, at + 6.0)
            } else if i == last {
                Action::Play(at - 6.0, at + 1.0)
            } else {
                Action::Play(at - 4.0, at + 3.0)
            }
        };
        let nudge = |i: usize, d: f64| Action::Move(i, Self::clamp(view, i, view.points[i] + d));

        // ---------- clavier (hors champ de texte) ----------
        if !ui.ctx().egui_wants_keyboard_input() {
            ui.input_mut(|input| {
                if input.consume_key(Modifiers::SHIFT, Key::ArrowLeft) {
                    actions.push(nudge(*selected, -1.0));
                } else if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                    actions.push(nudge(*selected, -0.1));
                }
                if input.consume_key(Modifiers::SHIFT, Key::ArrowRight) {
                    actions.push(nudge(*selected, 1.0));
                } else if input.consume_key(Modifiers::NONE, Key::ArrowRight) {
                    actions.push(nudge(*selected, 0.1));
                }
                if input.consume_key(Modifiers::NONE, Key::PageUp) {
                    *selected = selected.saturating_sub(1);
                }
                if input.consume_key(Modifiers::NONE, Key::PageDown) {
                    *selected = (*selected + 1).min(last);
                }
                if input.consume_key(Modifiers::NONE, Key::Space) {
                    actions.push(listen(*selected));
                }
                if input.consume_key(Modifiers::NONE, Key::Enter) {
                    actions.push(Action::Validate(*selected));
                }
            });
        }

        self.overview_view(ui, p, view, selected, &mut actions);

        // ---------- repère choisi ----------
        ui.horizontal(|ui| {
            if ui.add_enabled(*selected > 0, egui::Button::new("◀").min_size(vec2(38.0, 34.0))).clicked() {
                *selected -= 1;
            }
            ui.add_space(6.0);
            ui.label(egui::RichText::new(format!("{} {}/{}", lang.t("Repère", "Marker"), *selected + 1, last + 1)).small().color(p.muted));
            let label = if *selected == 0 {
                format!("{} {}", lang.t("Début de", "Start of"), view.labels[0])
            } else if *selected == last {
                format!("{} {}", lang.t("Fin de", "End of"), view.labels[last - 1])
            } else {
                format!("{} → {}", view.labels[*selected - 1], view.labels[*selected])
            };
            ui.label(egui::RichText::new(label).strong().size(17.0));
            ui.monospace(time(view.points[*selected], 1));
            if !view.confident[*selected] {
                ui.colored_label(p.warn, lang.t("⚠ À vérifier", "⚠ Check"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(*selected < last, egui::Button::new("▶").min_size(vec2(38.0, 34.0))).clicked() {
                    *selected += 1;
                }
            });
        });

        self.loupe_view(ui, p, view, *selected, &mut actions);

        let i = *selected;
        ui.horizontal_wrapped(|ui| {
            for (text, d) in [("−1 s", -1.0), ("−0,1", -0.1), ("+0,1", 0.1), ("+1 s", 1.0)] {
                if ui.button(text).clicked() {
                    actions.push(nudge(i, d));
                }
            }
            let text = if playing { lang.t("■ Arrêter", "■ Stop") } else { lang.t("▶ Écouter la transition", "▶ Listen to transition") };
            if ui.add(theme::primary(p, text)).clicked() {
                actions.push(listen(i));
            }
            if i < last && ui.button(format!("▶ {} {}", lang.t("Début de", "Start of"), view.labels[i])).clicked() {
                actions.push(Action::Play(view.points[i], view.points[i] + 8.0));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if !view.confident[i] && ui.button(egui::RichText::new(lang.t("✓ C’est bon", "✓ Looks good")).color(p.ok)).clicked() {
                actions.push(Action::Validate(i));
            }
            let moved = view.auto.get(i).is_some_and(|&a| (a - view.points[i]).abs() > 0.05);
            if moved && ui.button(lang.t("↺ Remettre l’auto", "↺ Reset to auto")).clicked() {
                actions.push(Action::Move(i, view.auto[i]));
            }
            if doubtful.iter().any(|&d| d != i) {
                let text = format!("{} ({})", lang.t("⚠ À vérifier", "⚠ To check"), doubtful.len());
                if ui.button(egui::RichText::new(text).color(p.warn)).clicked() {
                    *selected = doubtful.iter().copied().find(|&d| d > i).unwrap_or(doubtful[0]);
                }
            }
            ui.separator();
            for zoom in [6.0, 15.0, 40.0] {
                if ui.selectable_label(self.span == zoom, format!("{zoom:.0} s")).clicked() {
                    self.span = zoom;
                }
            }
        });
        theme::muted(
            ui,
            lang.t(
                "Clique dans la loupe là où commence la piste suivante (aimant sur les silences, Maj = sans aimant). Clavier : ← → 0,1 s · Maj+← → 1 s · Espace écouter · Page↑/↓ repère · Entrée valider.",
                "Click in the magnifier where the next track starts (snaps to silences, Shift = no snapping). Keys: ← → 0.1 s · Shift+← → 1 s · Space listen · PgUp/PgDn marker · Enter validate.",
            ),
        );
        actions
    }

    fn overview_view(&mut self, ui: &mut egui::Ui, p: Palette, view: &View, selected: &mut usize, actions: &mut Vec<Action>) {
        let width = ui.available_width().max(200.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, OVERVIEW_HEIGHT), Sense::click_and_drag());
        let seconds_to_x = |s: f64| rect.left() + (s / view.duration) as f32 * width;
        let x_to_seconds = |x: f32| f64::from((x - rect.left()) / width) * view.duration;
        let pixels_per_second = f64::from(width) / view.duration;
        let nearest = |t: f64| {
            (0..view.points.len())
                .min_by(|&a, &b| (view.points[a] - t).abs().total_cmp(&(view.points[b] - t).abs()))
                .unwrap_or(0)
        };

        if let Some(pointer) = response.interact_pointer_pos() {
            let t = x_to_seconds(pointer.x);
            if response.drag_started() || response.clicked() {
                // le repère le plus proche ; il se déplace si on le saisit à moins de 10 px
                let origin = ui.input(|i| i.pointer.press_origin()).map_or(t, |o| x_to_seconds(o.x));
                let near = nearest(origin);
                *selected = near;
                if response.drag_started() && (view.points[near] - origin).abs() * pixels_per_second <= 10.0 {
                    self.dragging = Some(Drag::Overview);
                }
            } else if response.dragged() && self.dragging == Some(Drag::Overview) {
                actions.push(Action::Move(*selected, Self::clamp(view, *selected, t)));
                self.center = view.points[*selected];
            }
        }
        if response.drag_stopped() {
            self.dragging = None;
        }
        if let Some(hover) = response.hover_pos() {
            let t = x_to_seconds(hover.x);
            let on_marker = (view.points[nearest(t)] - t).abs() * pixels_per_second <= 10.0;
            ui.ctx().set_cursor_icon(if on_marker { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::PointingHand });
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 10, p.sunken);
        let last = view.points.len() - 1;
        for k in 0..last {
            let (a, b) = (seconds_to_x(view.points[k]), seconds_to_x(view.points[k + 1]));
            let band = Rect::from_min_max(pos2(a, rect.top()), pos2(b, rect.bottom()));
            painter.rect_filled(band, 0, p.accent.gamma_multiply(if k % 2 == 1 { 0.05 } else { 0.13 }));
            if b - a > 26.0 {
                painter.text(pos2((a + b) / 2.0, rect.top() + 3.0), Align2::CENTER_TOP, &view.labels[k], FontId::proportional(11.0), p.fg);
            }
        }
        let middle = rect.top() + OVERVIEW_HEIGHT / 2.0 + 6.0;
        let amplitude = OVERVIEW_HEIGHT / 2.0 - 12.0;
        let columns = width as usize;
        for x in 0..columns {
            let a = x * COLUMNS / columns;
            let b = ((x + 1) * COLUMNS / columns).max(a + 1).min(COLUMNS);
            let h = (self.overview[a..b].iter().fold(0.0f32, |m, &v| m.max(v)) * amplitude).max(1.0);
            painter.vline(rect.left() + x as f32 + 0.5, middle - h..=middle + h, Stroke::new(1.0, p.wave));
        }
        for anchor in view.anchors.iter().flatten() {
            let a = seconds_to_x(anchor.time);
            let b = seconds_to_x(anchor.time + anchor.length).max(a + 2.0);
            painter.rect_filled(Rect::from_min_max(pos2(a, rect.bottom() - 4.0), pos2(b, rect.bottom())), 0, p.ok);
        }
        for (i, &point) in view.points.iter().enumerate() {
            let x = seconds_to_x(point);
            let color = if i == *selected { p.fg } else if view.confident[i] { p.accent } else { p.warn };
            painter.vline(x, rect.y_range(), Stroke::new(if i == *selected { 3.0 } else { 2.0 }, color));
            if !view.confident[i] {
                painter.circle_filled(pos2(x, rect.bottom() - 10.0), 4.0, p.warn);
            }
        }
        let zone = Rect::from_min_max(
            pos2(seconds_to_x(self.center - self.span / 2.0), rect.top() + 0.5),
            pos2(seconds_to_x(self.center + self.span / 2.0), rect.bottom() - 0.5),
        );
        painter.rect_stroke(zone, 2, Stroke::new(1.0, p.fg.gamma_multiply(0.4)), egui::StrokeKind::Inside);
        if let Some(t) = view.play_time {
            painter.vline(seconds_to_x(t), rect.y_range(), Stroke::new(1.5, p.fg));
        }
    }

    fn loupe_view(&mut self, ui: &mut egui::Ui, p: Palette, view: &View, selected: usize, actions: &mut Vec<Action>) {
        let width = ui.available_width().max(200.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, LOUPE_HEIGHT), Sense::click_and_drag());
        let span = self.span;
        let from = (self.center - span / 2.0).min(view.duration - span).max(0.0);
        let seconds_to_x = |s: f64| rect.left() + ((s - from) / span) as f32 * width;
        let x_to_seconds = |x: f32| from + f64::from((x - rect.left()) / width) * span;

        if response.drag_started() {
            self.dragging = Some(Drag::Loupe);
        }
        if let Some(pointer) = response.interact_pointer_pos() {
            if response.dragged() || response.clicked() {
                let free = ui.input(|i| i.modifiers.shift);
                let t = self.snap(view, x_to_seconds(pointer.x), f64::from(width) / span, free);
                actions.push(Action::Move(selected, Self::clamp(view, selected, t)));
            }
        }
        if response.drag_stopped() || response.clicked() {
            self.dragging = None;
            self.snapped = false;
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 10, p.sunken);
        let last = view.points.len() - 1;
        let floor = rect.bottom() - 18.0;
        for k in 0..last {
            let a = seconds_to_x(view.points[k]).max(rect.left());
            let b = seconds_to_x(view.points[k + 1]).min(rect.right());
            if b > a {
                let band = Rect::from_min_max(pos2(a, rect.top()), pos2(b, rect.bottom()));
                painter.rect_filled(band, 0, p.accent.gamma_multiply(if k % 2 == 1 { 0.05 } else { 0.12 }));
            }
        }
        let step = if span <= 8.0 { 1.0 } else if span <= 20.0 { 2.0 } else { 5.0 };
        let mut tick = (from / step).ceil() * step;
        while tick <= from + span {
            let x = seconds_to_x(tick);
            painter.vline(x, floor + 2.0..=floor + 7.0, Stroke::new(1.0, p.line));
            painter.text(pos2(x, rect.bottom() - 1.0), Align2::CENTER_BOTTOM, time(tick, 0), FontId::monospace(10.0), p.muted);
            tick += step;
        }
        // forme d'onde détaillée (échelle racine : les passages calmes restent visibles)
        let middle = rect.top() + (LOUPE_HEIGHT - 18.0) / 2.0 + 8.0;
        let amplitude = (LOUPE_HEIGHT - 18.0) / 2.0 - 10.0;
        let columns = width as usize;
        let first = from * view.sample_rate;
        let per = span * view.sample_rate / columns as f64;
        for x in 0..columns {
            let a = (first + x as f64 * per) as usize;
            let b = ((first + (x + 1) as f64 * per) as usize).min(view.pcm.len());
            let level = if a < b { peak_of(&view.pcm[a..b], 1) } else { 0.0 };
            let h = ((level / self.peak).sqrt() * amplitude).max(0.5);
            painter.vline(rect.left() + x as f32 + 0.5, middle - h..=middle + h, Stroke::new(1.0, p.wave));
        }
        for &candidate in view.candidates {
            let x = seconds_to_x(candidate);
            if x >= rect.left() && x <= rect.right() {
                painter.add(Shape::convex_polygon(
                    vec![pos2(x - 4.0, rect.top()), pos2(x + 4.0, rect.top()), pos2(x, rect.top() + 6.0)],
                    p.muted,
                    Stroke::NONE,
                ));
            }
        }
        for anchor in view.anchors.iter().flatten() {
            let a = seconds_to_x(anchor.time).max(rect.left());
            let b = seconds_to_x(anchor.time + anchor.length).min(rect.right());
            if b > a {
                painter.rect_filled(Rect::from_min_max(pos2(a, floor - 4.0), pos2(b, floor - 1.0)), 0, p.ok);
            }
        }
        for (i, &point) in view.points.iter().enumerate() {
            if i != selected {
                let color = if view.confident[i] { p.accent } else { p.warn };
                painter.vline(seconds_to_x(point), rect.top()..=floor, Stroke::new(2.0, color));
            }
        }
        // repère choisi : poignée et noms des pistes de part et d'autre
        let x = seconds_to_x(view.points[selected]);
        let color = if view.confident[selected] { p.accent } else { p.warn };
        painter.vline(x, rect.top()..=floor, Stroke::new(3.0, color));
        painter.rect_filled(Rect::from_min_size(pos2(x - 9.0, rect.top()), vec2(18.0, 16.0)), 4, color);
        painter.text(pos2(x, rect.top() + 8.0), Align2::CENTER_CENTER, "⇔", FontId::proportional(11.0), Color32::WHITE);
        let font = FontId::proportional(12.0);
        if selected > 0 {
            painter.text(pos2(x - 14.0, rect.top() + 28.0), Align2::RIGHT_CENTER, format!("◀ {}", view.labels[selected - 1]), font.clone(), p.fg);
        }
        if selected < last {
            painter.text(pos2(x + 14.0, rect.top() + 28.0), Align2::LEFT_CENTER, format!("{} ▶", view.labels[selected]), font.clone(), p.fg);
        }
        if self.snapped && self.dragging.is_some() {
            painter.text(pos2(x, rect.top() + 48.0), Align2::CENTER_CENTER, "● aimant", font, color);
        }
        if let Some(t) = view.play_time.filter(|&t| t >= from && t <= from + span) {
            painter.vline(seconds_to_x(t), rect.top()..=floor, Stroke::new(1.5, p.fg));
        }
    }
}
