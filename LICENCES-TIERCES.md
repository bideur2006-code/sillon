# Composants tiers

Le code de Sillon est sous licence [MIT](LICENSE). Il utilise ces composants, qui gardent
leur propre licence :

| Composant | Rôle | Licence |
|---|---|---|
| [Svelte](https://github.com/sveltejs/svelte) | interface | MIT |
| [browser-id3-writer](https://github.com/egoroof/browser-id3-writer) | tags des morceaux découpés | MIT |
| [JSZip](https://github.com/Stuk/jszip) | export zip | MIT (au choix : MIT ou GPL-3.0) |
| [taglib-wasm](https://github.com/CharlesWiltgen/TagLib-Wasm) | mode Tags (code JavaScript) | MIT |
| [TagLib](https://taglib.org/), compilé dans `taglib-web.wasm` | lecture et écriture des tags | LGPL-2.1-or-later ou MPL-1.1 — texte : [licences/LGPL-2.1.txt](licences/LGPL-2.1.txt) |
| [Electron](https://github.com/electron/electron) | application de bureau | MIT (embarque Chromium et ses composants) |

TagLib est utilisé sans modification. Son code source et la façon de reconstruire le fichier
`.wasm` sont disponibles dans le dépôt de taglib-wasm ; on peut remplacer ce fichier par sa
propre version puis recompiler Sillon.

## Services en ligne interrogés

[MusicBrainz](https://musicbrainz.org/), [Discogs](https://www.discogs.com/),
[Cover Art Archive](https://coverartarchive.org/), Apple Music (API iTunes) et, pour les
images Discogs, le relais [wsrv.nl](https://wsrv.nl/). Chacun a ses conditions d'utilisation.
Les pochettes et les informations d'albums appartiennent à leurs ayants droit. Sillon n'est
affilié à aucun de ces services.
