//! Recherche d'un album (utilisée par la découpe et par le mode Tags).

use super::i18n::Lang;
use super::images::Thumbnails;
use super::task::{take, Task};
use super::theme;
use eframe::egui::{self, RichText};
use sillon::discogs::{self, Release};
use sillon::http::NetError;
use sillon::musicbrainz;

#[derive(Clone)]
enum Source {
    Discogs(u64),
    MusicBrainz(String),
}

#[derive(Clone)]
struct Hit {
    title: String,
    details: String,
    label: String,
    thumb: String,
    tracks: u32,
    source: Source,
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    url: String,
    paste: bool,
    results: Vec<Hit>,
    searched: bool,
    searching: Option<Task<Result<Vec<Hit>, NetError>>>,
    opening: Option<Task<Result<Release, NetError>>>,
    error: Option<String>,
}

fn search(query: &str, vinyl_only: bool) -> Result<Vec<Hit>, NetError> {
    if let Some(found) = discogs::has_token().then(|| discogs::search(query, vinyl_only).ok()).flatten() {
        return Ok(found
            .into_iter()
            .map(|r| {
                let formats = r.format.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                let join = |parts: &[&String]| {
                    parts.iter().filter(|p| !p.is_empty()).map(|p| p.as_str()).collect::<Vec<_>>().join(" · ")
                };
                Hit {
                    details: join(&[&r.year, &r.country, &formats]),
                    label: join(&[r.label.first().unwrap_or(&String::new()), &r.catno]),
                    title: r.title,
                    thumb: r.thumb,
                    tracks: 0,
                    source: Source::Discogs(r.id),
                }
            })
            .collect());
    }
    // sans token Discogs, MusicBrainz sert d'index : la fiche Discogs liée est chargée ensuite
    Ok(musicbrainz::search(query, vinyl_only)?
        .into_iter()
        .map(|h| Hit {
            title: h.title,
            details: h.details,
            label: h.label,
            thumb: h.thumb,
            tracks: h.track_count,
            source: Source::MusicBrainz(h.mbid),
        })
        .collect())
}

impl Search {
    pub fn reset(&mut self, query: String) {
        *self = Self { query, ..Default::default() };
    }

    fn start(&mut self, ctx: &egui::Context, vinyl_only: bool) {
        let query = self.query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.error = None;
        self.searching = Some(Task::run(ctx, move || search(&query, vinyl_only)));
    }

    fn open_url(&mut self, ctx: &egui::Context, vinyl_only: bool, lang: Lang) {
        let input = self.url.trim().to_owned();
        self.error = None;
        if let Some(mbid) = musicbrainz::parse_url(&input) {
            self.opening = Some(Task::run(ctx, move || musicbrainz::release_from_mb(&mbid, vinyl_only)));
        } else if let Some(link) = discogs::parse_url(&input) {
            self.opening = Some(Task::run(ctx, move || {
                let direct = if discogs::has_token() {
                    match &link {
                        discogs::Link::Release(id) => discogs::release(*id),
                        discogs::Link::Master(id) => discogs::release_from_master(*id),
                    }
                } else {
                    Err(NetError::Auth)
                };
                // sans token (ou token refusé) : la même fiche, lue sur MusicBrainz
                match direct {
                    Err(NetError::Auth) => musicbrainz::release_from_discogs_link(&link, vinyl_only),
                    other => other,
                }
            }));
        } else {
            self.error = Some(lang.t("Adresse Discogs ou MusicBrainz non reconnue.", "Unrecognised Discogs or MusicBrainz link.").to_owned());
        }
    }

    /// Affiche la recherche ; renvoie la fiche quand l'une d'elles vient d'être chargée.
    /// `expected` : nombre de fichiers, pour signaler les éditions qui correspondent.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        lang: Lang,
        thumbs: &mut Thumbnails,
        vinyl_only: bool,
        expected: Option<usize>,
        mut extra: impl FnMut(&mut egui::Ui),
    ) -> Option<Release> {
        let p = theme::palette(ui);
        let mut chosen = None;
        match take(&mut self.opening) {
            Some(Ok(release)) => chosen = Some(release),
            Some(Err(e)) => self.error = Some(lang.net_error(e).to_owned()),
            None => {}
        }
        match take(&mut self.searching) {
            Some(Ok(mut results)) => {
                if let Some(n) = expected {
                    results.sort_by_key(|h| h.tracks as usize != n);
                }
                self.results = results;
                self.searched = true;
            }
            Some(Err(e)) => self.error = Some(lang.net_error(e).to_owned()),
            None => {}
        }

        ui.horizontal(|ui| {
            let (text, hint, button) = if self.paste {
                (&mut self.url, "https://www.discogs.com/release/…", lang.t("Ouvrir", "Open"))
            } else {
                (&mut self.query, lang.t("Artiste, album…", "Artist, album…"), lang.t("Chercher", "Search"))
            };
            let width = (ui.available_width() - 110.0).max(120.0);
            let field = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width).margin(egui::vec2(10.0, 7.0)));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.add(theme::primary(p, button)).clicked() || enter {
                if self.paste {
                    self.open_url(ui.ctx(), vinyl_only, lang);
                } else {
                    self.start(ui.ctx(), vinyl_only);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let toggle = if self.paste {
                lang.t("Chercher plutôt", "Search instead")
            } else {
                lang.t("J’ai un lien Discogs ou MusicBrainz", "I have a Discogs or MusicBrainz link")
            };
            if ui.link(toggle).clicked() {
                self.paste = !self.paste;
                self.error = None;
            }
            extra(ui);
        });
        if let Some(error) = &self.error {
            ui.colored_label(p.error, error);
        }
        if self.searching.is_some() {
            theme::busy(ui, lang.t("Recherche…", "Searching…"));
        }
        if self.opening.is_some() {
            theme::busy(ui, lang.t("Chargement de la fiche…", "Loading the release…"));
        }
        if self.paste {
            return chosen;
        }
        if self.searched && self.results.is_empty() {
            theme::muted(ui, lang.t("Aucun résultat. Essaie avec moins de mots.", "No results. Try fewer words."));
        }
        let mut open = None;
        for (i, hit) in self.results.iter().enumerate() {
            let response = ui
                .push_id(i, |ui| {
                    theme::card(p)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                thumbs.show(ui, &hit.thumb, 58.0, egui::Sense::hover());
                                ui.vertical(|ui| {
                                    ui.add(egui::Label::new(RichText::new(&hit.title).strong()).truncate());
                                    theme::muted(ui, hit.details.clone());
                                    let mut line = hit.label.clone();
                                    if hit.tracks > 0 {
                                        if !line.is_empty() {
                                            line += " · ";
                                        }
                                        line += &format!("{} {}", hit.tracks, lang.t("pistes", "tracks"));
                                    }
                                    let same = expected == Some(hit.tracks as usize);
                                    ui.label(RichText::new(line).small().color(if same { p.ok } else { p.muted }));
                                });
                            });
                        })
                        .response
                })
                .inner;
            let click = ui.interact(response.rect, ui.scope_id().with(("resultat", i)), egui::Sense::click());
            if click.hovered() {
                ui.painter().rect_stroke(response.rect, 10, egui::Stroke::new(1.5, p.accent), egui::StrokeKind::Inside);
            }
            if click.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && self.opening.is_none() {
                open = Some(hit.source.clone());
            }
        }
        if let Some(source) = open {
            self.error = None;
            self.opening = Some(Task::run(ui.ctx(), move || match source {
                Source::Discogs(id) => match discogs::release(id) {
                    Err(NetError::Auth) => musicbrainz::release_from_discogs_link(&discogs::Link::Release(id), vinyl_only),
                    other => other,
                },
                Source::MusicBrainz(mbid) => musicbrainz::release_from_mb(&mbid, vinyl_only),
            }));
        }
        chosen
    }
}
