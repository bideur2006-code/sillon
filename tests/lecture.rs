//! Lecture sur la vraie carte son (lancé à la main avec SILLON_LECTURE=<mp3 silencieux>).

#[test]
fn lecture_sur_la_carte_son() {
    let Ok(path) = std::env::var("SILLON_LECTURE") else { return };
    let index = sillon::mp3::index_mp3(std::fs::read(path).unwrap()).unwrap();
    let mut player = sillon::audio::Player::default();
    let before = std::time::Instant::now();
    player.play_range(&index, 1.0, 3.0).unwrap();
    println!("préparation : {} ms", before.elapsed().as_millis());
    std::thread::sleep(std::time::Duration::from_millis(900));
    let t = player.time().expect("la lecture doit être en cours");
    println!("position après 0,9 s : {t:.2} s");
    assert!(t > 1.5 && t < 2.3, "{t}");
    std::thread::sleep(std::time::Duration::from_millis(1900));
    assert!(player.time().is_none(), "la lecture doit s'arrêter à la fin du passage");
}
