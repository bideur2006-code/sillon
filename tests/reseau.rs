//! Essais qui interrogent les vrais services : `cargo test --test reseau -- --ignored`.

use sillon::discogs::Link;
use sillon::musicbrainz::release_from_discogs_link;

#[test]
#[ignore = "réseau"]
fn lien_discogs_sans_token() {
    let r = release_from_discogs_link(&Link::Release(249504), true).unwrap();
    assert!(r.from_musicbrainz);
    assert!(!r.tracklist.is_empty());
    println!("édition : {} ({:?}), {} pistes", r.title, r.year, r.tracklist.len());
    let m = release_from_discogs_link(&Link::Master(1000), true).unwrap();
    println!("master : {} ({:?}), {} pistes", m.title, m.year, m.tracklist.len());
    assert!(!m.tracklist.is_empty());
}

/// Avec la clé de l'application : `build/paquets.sh` la fournit ; ici, lancer avec
/// `set -a; . ~/.config/sillon-compilation/discogs.env; set +a` avant cargo test.
#[test]
#[ignore = "réseau"]
fn discogs_avec_cle_application() {
    if !sillon::discogs::has_app_key() {
        eprintln!("pas de clé Discogs dans cette compilation : essai sauté");
        return;
    }
    let found = sillon::discogs::search("nirvana nevermind", true).unwrap();
    assert!(!found.is_empty());
    let r = sillon::discogs::release(found[0].id).unwrap();
    println!("Discogs : {} — {} pistes", r.title, r.tracklist.len());
    assert!(!r.from_musicbrainz && !r.tracklist.is_empty());
}
