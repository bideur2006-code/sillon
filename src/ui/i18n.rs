//! Interface en français ou en anglais : les deux textes sont écrits côte à côte.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Fr,
    En,
}

impl Lang {
    pub fn t<'a>(self, fr: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Fr => fr,
            Lang::En => en,
        }
    }

    pub fn system() -> Self {
        let value = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
        // sous Windows ces variables n'existent pas : français par défaut
        match value {
            Some(v) if !v.starts_with("fr") => Lang::En,
            _ => Lang::Fr,
        }
    }

    pub fn net_error(self, e: sillon::http::NetError) -> &'static str {
        use sillon::http::NetError as E;
        match (self, e) {
            (Lang::Fr, E::RateLimit) => "Le service limite les requêtes : réessaie dans une minute.",
            (Lang::Fr, E::NotFound) => "Fiche introuvable.",
            (Lang::Fr, E::Auth) => "Discogs refuse l’accès sans token valide : ajoute ton token dans Réglages (en haut à droite) (compte Discogs gratuit).",
            (Lang::Fr, E::Network) => "Impossible de joindre le service. Vérifie la connexion.",
            (Lang::En, E::RateLimit) => "Rate limit reached: try again in a minute.",
            (Lang::En, E::NotFound) => "Release not found.",
            (Lang::En, E::Auth) => "Discogs refuses access without a valid token: add yours in Settings (top right) (free Discogs account).",
            (Lang::En, E::Network) => "Could not reach the service. Check your connection.",
        }
    }
}
