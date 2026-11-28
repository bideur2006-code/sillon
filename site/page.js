'use strict';

// ---------- langue : ?lang=, puis le dernier choix, puis celle du navigateur ----------
const TEXTES = {
  fr: {
    titre: 'Sillon — découpe tes vinyles et range les tags de ta musique',
    description: 'Application libre pour Linux et Windows : découpe l’enregistrement d’un vinyle en pistes nommées et remet les bonnes métadonnées dans tes fichiers audio.',
    face: 'Exemple : une face découpée en trois pistes',
    decoupe: 'Écran de vérification des coupes : la forme d’onde, la loupe et les trois pistes',
    tags: 'Mode Tags : chaque fichier associé à une piste, avec un fichier vide signalé',
  },
  en: {
    titre: 'Sillon — split your vinyl rips and tidy your music tags',
    description: 'Open-source app for Linux and Windows: split a vinyl recording into named tracks and put the right metadata back into your audio files.',
    face: 'Example: one record side split into three tracks',
    decoupe: 'Cut review screen: the waveform, the zoom view and the three tracks (French interface)',
    tags: 'Tag mode: each file matched to a track, with an empty file flagged (French interface)',
  },
};

function memoire(valeur) {
  try {
    if (valeur) localStorage.setItem('langue', valeur);
    return localStorage.getItem('langue');
  } catch { return null; }             // stockage refusé par le navigateur
}

function choisirLangue(langue) {
  const t = TEXTES[langue];
  document.documentElement.lang = langue;
  document.title = t.titre;
  document.querySelector('meta[name=description]').content = t.description;
  document.querySelector('.face').setAttribute('aria-label', t.face);
  document.querySelector('img[src="/capture-decoupe.png"]').alt = t.decoupe;
  document.querySelector('img[src="/capture-tags.png"]').alt = t.tags;
  for (const b of document.querySelectorAll('[data-langue]')) b.setAttribute('aria-pressed', b.dataset.langue === langue);
}

const demandee = new URLSearchParams(location.search).get('lang') || memoire() || (navigator.language || 'fr').slice(0, 2);
choisirLangue(demandee === 'fr' ? 'fr' : 'en');
document.querySelector('.langues').hidden = false;
for (const b of document.querySelectorAll('[data-langue]')) {
  b.addEventListener('click', () => { memoire(b.dataset.langue); choisirLangue(b.dataset.langue); });
}

// ---------- bouton principal : adapté au système du visiteur ----------
// Android et ChromeOS se disent aussi « Linux » : ils sont écartés d'abord.
function systeme() {
  const ua = navigator.userAgent;
  if (/Android|iPhone|iPad|iPod|CrOS|Windows Phone/i.test(ua)) return 'sans-version';
  if (/Windows/i.test(ua)) return 'windows';
  if (/Macintosh|Mac OS/i.test(ua)) return 'sans-version';
  return /Linux|X11/i.test(ua) ? 'linux' : 'inconnu';
}

const os = systeme();
if (os === 'windows' || os === 'linux') {
  for (const e of document.querySelectorAll('[data-os]')) e.hidden = e.dataset.os !== os;
} else if (os === 'sans-version') {
  document.getElementById('sans-version').hidden = false;
}

// ---------- téléchargements : les fichiers de la dernière release GitHub ----------
// Sans réponse de GitHub, les boutons gardent leur lien vers la page « dernière release ».
const FICHIERS = { deb: /\.deb$/i, rpm: /\.rpm$/i, exe: /windows.*\.exe$/i, sommes: /^SHA256SUMS/i };
const COMMANDES = { deb: 'sudo apt install ./', rpm: 'sudo dnf install ./' };

fetch('https://api.github.com/repos/bideur2006-code/sillon/releases/latest', { headers: { Accept: 'application/vnd.github+json' } })
  .then(r => { if (!r.ok) throw new Error(r.status); return r.json(); })
  .then(release => {
    document.getElementById('version').textContent = '(' + release.tag_name.replace(/^v/, '') + ')';
    for (const [cle, motif] of Object.entries(FICHIERS)) {
      const f = release.assets.find(a => motif.test(a.name));
      // On n'accepte qu'un lien de téléchargement du dépôt.
      if (!f || !f.browser_download_url.startsWith('https://github.com/bideur2006-code/sillon/releases/download/')) continue;
      for (const a of document.querySelectorAll(`[data-fichier="${cle}"]`)) a.href = f.browser_download_url;
      const code = document.querySelector(`[data-commande="${cle}"]`);
      if (code) code.textContent = COMMANDES[cle] + f.name;
    }
  })
  .catch(() => {});
