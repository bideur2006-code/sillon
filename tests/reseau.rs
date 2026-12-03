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
