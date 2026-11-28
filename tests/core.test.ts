import { describe, expect, it } from 'vitest'
import fs from 'node:fs'
import { indexMp3, cutMp3, parseHeader } from '../src/lib/mp3'
import { computeEnvelope, detect, DEFAULT_SETTINGS } from '../src/lib/detect'
import { buildSides, parsePosition, parseDuration, fillDurations, shiftBoundary, completeDurations } from '../src/lib/tracklist'
import { parseDiscogsUrl, joinArtists } from '../src/lib/discogs'
import { sanitize, trackFileNames, albumFolder } from '../src/lib/export'
import type { Release } from '../src/lib/discogs'

const fixture = (n: string) => {
  const b = fs.readFileSync(new URL('./fixtures/' + n, import.meta.url))
  return b.buffer.slice(b.byteOffset, b.byteOffset + b.length) as ArrayBuffer
}

describe('mp3', () => {
  it('indexe les trames en sautant ID3 et l’en-tête Xing', () => {
    const idx = indexMp3(fixture('tone-gap-tone.mp3'))
    expect(idx.duration).toBeGreaterThan(7.9)
    expect(idx.duration).toBeLessThan(8.2)
    expect(idx.vbr).toBe(true)
  })
  it('découpe sans réencodage : trames valides et durée juste', () => {
    const idx = indexMp3(fixture('tone-gap-tone.mp3'))
    const out = cutMp3(idx, 1, 4)
    const re = indexMp3(out.buffer as ArrayBuffer)
    expect(re.duration).toBeCloseTo(3, 1)
    // la première trame est l'en-tête Xing ajouté pour le VBR
    const h = parseHeader(out, 0)!
    const tag = String.fromCharCode(...out.subarray(4 + 32, 4 + 36))
    expect(h).not.toBeNull()
    expect(tag).toBe('Xing')
  })
  it('réservoir de bits : la 1re trame découpée ne pointe plus vers des octets absents', () => {
    const idx = indexMp3(fixture('tone-gap-tone.mp3'))
    for (const t of [0.5, 2.9, 3.4, 4.7]) {
      const out = cutMp3(idx, t, t + 2)
      const re = indexMp3(out.buffer as ArrayBuffer)
      // première trame audio : main_data_begin doit être couvert par les trames gardées
      const o = re.offsets[0]
      const mdb = (out[o + 4] << 1) | (out[o + 5] >> 7)
      expect(mdb).toBe(0)
    }
  })
  it('refuse un fichier qui n’est pas un MP3', () => {
    expect(() => indexMp3(new TextEncoder().encode('hello world'.repeat(50)).buffer)).toThrow()
  })
})

/** Signal synthétique : bruit de vinyle + morceaux séparés par des silences */
function synth(parts: [kind: 'n' | 'm', seconds: number][], sr = 8000) {
  const total = parts.reduce((a, p) => a + p[1], 0)
  const x = new Float32Array(Math.round(total * sr))
  let i = 0
  let seed = 7
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 2 - 1
  for (const [k, d] of parts) {
    for (let j = 0; j < Math.round(d * sr); j++, i++) {
      x[i] = k === 'm' ? 0.3 * Math.sin((2 * Math.PI * 220 * j) / sr) + 0.02 * rnd() : 0.002 * rnd() + (rnd() > 0.9995 ? 0.3 : 0)
    }
  }
  return computeEnvelope([x], sr)
}

describe('détection', () => {
  const env = synth([['n', 4], ['m', 40], ['n', 2], ['m', 70], ['n', 1.5], ['m', 35], ['n', 8]])
  // vraies reprises : 46 et 117.5 ; musique de 4 à 152.5
  it('avec durées Discogs approximatives', () => {
    const d = detect(env, [42, 69, 37], DEFAULT_SETTINGS)
    expect(d.cuts.map((c) => c.time)).toEqual([expect.closeTo(45.5, 0), expect.closeTo(117, 0)])
    expect(d.cuts.every((c) => c.confident)).toBe(true)
    expect(d.start).toBeGreaterThan(3)
    expect(d.start).toBeLessThan(4)
    expect(d.end).toBeGreaterThan(152.5)
    expect(d.end).toBeLessThan(155)
  })
  it('sans durées, avec le nombre de pistes', () => {
    const d = detect(env, [null, null, null], DEFAULT_SETTINGS)
    expect(d.cuts.map((c) => c.time)).toEqual([expect.closeTo(45.5, 0), expect.closeTo(117, 0)])
  })
})

describe('tracklist Discogs', () => {
  it('positions', () => {
    expect(parsePosition('A1')).toEqual({ side: 'A', n: 1 })
    expect(parsePosition('B-3')).toEqual({ side: 'B', n: 3 })
    expect(parsePosition('1-C2')).toEqual({ side: 'C', n: 2 })
    expect(parsePosition('A')).toEqual({ side: 'A', n: null })
    expect(parsePosition('AA2')).toEqual({ side: 'AA', n: 2 })
    expect(parseDuration('3:32')).toBe(212)
    expect(parseDuration('1:02:03')).toBe(3723)
    expect(parseDuration('')).toBeNull()
  })
  it('vraie fiche (single 45t)', () => {
    const r = JSON.parse(fs.readFileSync(new URL('./fixtures/release-249504.json', import.meta.url), 'utf8')) as Release
    const sides = buildSides(r)
    expect(sides.map((s) => [s.letter, s.disc, s.tracks[0].position, s.tracks[0].duration])).toEqual([
      ['A', 1, 'A1', 212],
      ['B', 1, 'B1', 210],
    ])
  })
  it('double album : faces C/D sur le disque 2, sous-pistes fusionnées, titres d’en-tête ignorés', () => {
    const r = {
      id: 1, title: 'X', artists: [{ name: 'Band (2)', join: '&' }, { name: 'Other' }],
      tracklist: [
        { position: '', type_: 'heading', title: 'Disc 1', duration: '' },
        { position: 'A1', type_: 'track', title: 'One', duration: '3:00' },
        { position: 'A2a', type_: 'track', title: 'Two', duration: '1:00' },
        { position: 'A2b', type_: 'track', title: 'Three', duration: '2:00' },
        { position: 'B1', type_: 'track', title: 'Four', duration: '' },
        { position: 'C1', type_: 'track', title: 'Five', duration: '' },
        { position: 'D1', type_: 'track', title: 'Six', duration: '', artists: [{ name: 'Guest' }] },
      ],
    } as unknown as Release
    const sides = buildSides(r)
    expect(sides.map((s) => `${s.disc}${s.letter}:${s.tracks.map((t) => t.position).join(',')}`)).toEqual([
      '1A:A1,A2', '1B:B1', '2C:C1', '2D:D1',
    ])
    expect(sides[0].tracks[1]).toMatchObject({ title: 'Two / Three', duration: 180 })
    expect(sides[3].tracks[0].artist).toBe('Guest')
    expect(sides[2].tracks[0].artist).toBe('Band & Other')
    expect(joinArtists(r.artists)).toBe('Band & Other')
    // durées reprises d'une autre édition
    const other = buildSides({ ...r, tracklist: [{ position: 'C1', type_: 'track', title: 'Five', duration: '4:10' }] } as Release)
    expect(fillDurations(sides[2], other)).toBe(true)
    expect(sides[2].tracks[0].duration).toBe(250)
  })
  it('fiche numérotée 1, 2, 3… : faces estimées en équilibrant les durées', () => {
    const durs = ['7:00', '5:28', '5:25', '4:27', '5:36', '3:37', '5:03', '5:42', '5:47', '6:06', '3:16', '2:46', '3:41', '3:39']
    const r = {
      id: 3, title: 'Profound Sounds', artists: [{ name: 'Josh Wink' }],
      formats: [{ name: 'Vinyl', qty: '2' }],
      tracklist: durs.map((d, i) => ({ position: String(i + 1), type_: 'track', title: `T${i + 1}`, duration: d })),
    } as unknown as Release
    const sides = buildSides(r)
    expect(sides.map((s) => s.letter)).toEqual(['A', 'B', 'C', 'D'])
    expect(sides.map((s) => s.disc)).toEqual([1, 1, 2, 2])
    expect(sides.every((s) => s.estimated)).toBe(true)
    expect(sides.flatMap((s) => s.tracks.map((t) => t.title))).toEqual(durs.map((_, i) => `T${i + 1}`))
    const lens = sides.map((s) => s.tracks.reduce((a, t) => a + t.duration!, 0))
    expect(Math.max(...lens) - Math.min(...lens)).toBeLessThan(400)
    expect(sides[1].tracks[0].position).toBe('B1')
    // déplacer la frontière A|B : la dernière piste de A passe en B1
    const moved = shiftBoundary(sides, 0, -1)
    expect(moved[1].tracks[0].title).toBe(sides[0].tracks.at(-1)!.title)
    expect(moved[0].tracks.length).toBe(sides[0].tracks.length - 1)
  })
  it('URLs Discogs', () => {
    expect(parseDiscogsUrl('https://www.discogs.com/release/249504-Rick-Astley-Never-Gonna-Give-You-Up')).toEqual({ type: 'release', id: 249504 })
    expect(parseDiscogsUrl('https://www.discogs.com/fr/master/96559-Rick-Astley')).toEqual({ type: 'master', id: 96559 })
    expect(parseDiscogsUrl('https://www.discogs.com/Rick-Astley/release/249504')).toEqual({ type: 'release', id: 249504 })
    expect(parseDiscogsUrl('[r249504]')).toEqual({ type: 'release', id: 249504 })
    expect(parseDiscogsUrl('n’importe quoi')).toBeNull()
  })
})

describe('nommage', () => {
  it('« 01 - Titre.mp3 », numéro sur tout le disque, rangé Artiste/Album', () => {
    const tr = (title: string, position: string) => ({ position, side: position[0], numberOnSide: Number(position.slice(1)), title, artist: 'A', duration: 1 })
    const A = { letter: 'A', disc: 1, tracks: [tr('One More Time', 'A1'), tr('Who? / What: "Live"', 'A2')] }
    const B = { letter: 'B', disc: 1, tracks: [tr('Superheroes', 'B1'), tr('', 'B2')] }
    const C = { letter: 'C', disc: 2, tracks: [tr('Encore', 'C1')] }
    const sides = [A, B, C]
    const album = { artist: 'AC/DC', album: 'Live.', discs: 1 }
    // face B exportée seule : la numérotation suit le disque (B1 = 03)
    expect(trackFileNames(album, sides, B.tracks.map((track) => ({ side: B, track })))).toEqual(['03 - Superheroes.mp3', '04 - B2.mp3'])
    expect(trackFileNames(album, sides, A.tracks.map((track) => ({ side: A, track })))).toEqual(['01 - One More Time.mp3', '02 - Who_ _ What_ _Live_.mp3'])
    // album de 2 disques : 1-01, 2-01…
    expect(trackFileNames({ ...album, discs: 2 }, sides, [{ side: A, track: A.tracks[0] }, { side: C, track: C.tracks[0] }])).toEqual([
      '1-01 - One More Time.mp3',
      '2-01 - Encore.mp3',
    ])
    expect(albumFolder(album)).toBe('AC_DC/Live')
    expect(albumFolder({ artist: '', album: 'CON', discs: 1 })).toBe('Artiste inconnu/_CON')
    expect(sanitize('  a   b. ')).toBe('a b')
  })
})

describe('détection : enchaînement sans silence (cas réel)', () => {
  it('fondu de sortie puis attaque immédiate, durées Discogs fausses de 10 s', () => {
    const sr = 8000
    const parts: [string, number][] = [['n', 3], ['fade', 60], ['m', 50], ['n', 1], ['m', 45], ['n', 4]]
    const total = parts.reduce((a, p) => a + p[1], 0)
    const x = new Float32Array(Math.round(total * sr))
    let i = 0
    let seed = 11
    const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 2 - 1
    for (const [k, d] of parts) {
      const n = Math.round(d * sr)
      for (let j = 0; j < n; j++, i++) {
        const tone = 0.3 * Math.sin((2 * Math.PI * 196 * j) / sr) + 0.02 * rnd()
        // morceau qui s'éteint en fondu sur ses 6 dernières secondes, sans blanc avant le suivant
        const g = k === 'fade' ? Math.min(1, Math.max(0.01, (n - j) / (6 * sr))) : 1
        x[i] = k === 'n' ? 0.002 * rnd() : tone * g
      }
    }
    const env = computeEnvelope([x], sr)
    // vraies reprises : 63 (fondu → attaque) et 114
    const d = detect(env, [70, 40, 52], DEFAULT_SETTINGS)
    expect(Math.abs(d.cuts[0].time - 63)).toBeLessThan(0.6)
    expect(Math.abs(d.cuts[1].time - 114)).toBeLessThan(0.6)
  })
})

describe('détection sur une face réaliste (peu de silence)', () => {
  it('2 % de silence seulement', () => {
    const env = synth([['n', 4], ['m', 306], ['n', 2.2], ['m', 262], ['n', 7]])
    const d = detect(env, [308, 261], DEFAULT_SETTINGS)
    // musique à 4 s, marge 0,3 s
    expect(Math.abs(d.start - 3.7)).toBeLessThan(0.1)
    expect(d.cuts[0].time).toBeCloseTo(311.7, 0)
    expect(d.cuts[0].confident).toBe(true)
    // musique jusqu'à 574.2, marge 1 s
    expect(Math.abs(d.end - 575.2)).toBeLessThan(0.1)
  })
})

describe('MusicBrainz (recherche sans token)', () => {
  it('fiche vinyle → lien Discogs, faces A–D, durées, pochette', async () => {
    const { lookupRelease, searchVinyl } = await import('../src/lib/musicbrainz')
    const json = fs.readFileSync(new URL('./fixtures/mb-discovery.json', import.meta.url), 'utf8')
    const calls: string[] = []
    const realFetch = globalThis.fetch
    globalThis.fetch = (async (url: string) => {
      calls.push(String(url))
      return new Response(String(url).includes('/release/?') ? '{"releases":[]}' : json, { status: 200 })
    }) as typeof fetch
    try {
      const mb = await lookupRelease('ac7518c6-b630-4761-99c7-6a94cc35a594')
      expect(mb.discogsId).toBe(2879)
      expect(mb.cover).toMatch(/coverartarchive\.org\/release\/ac7518c6.*front-1200/)
      const sides = buildSides(mb.release)
      expect(sides.map((s) => `${s.disc}${s.letter}${s.tracks.length}`)).toEqual(['1A3', '1B4', '2C4', '2D3'])
      expect(sides[0].tracks[0]).toMatchObject({ position: 'A1', title: 'One More Time', duration: 320 })
      expect(joinArtists(mb.release.artists)).toBe('Daft Punk')
      // fiche Discogs sans durées → complétée depuis MusicBrainz
      const discogsTracks = [
        { position: 'A1', type_: 'track', title: 'One More Time', duration: '' },
        { position: 'D3', type_: 'track', title: 'Too Long', duration: '' },
      ] as Release['tracklist']
      expect(completeDurations(discogsTracks, mb.release.tracklist).map((t) => t.duration)).toEqual(['5:20', '9:59'])
      await searchVinyl('Daft Punk: Discovery')
      expect(decodeURIComponent(calls.at(-1)!)).toContain(
        '(artist:daft OR release:daft) AND (artist:punk OR release:punk) AND (artist:discovery OR release:discovery) AND format:(vinyl OR "12\\" vinyl" OR "7\\" vinyl" OR "10\\" vinyl")',
      )
    } finally {
      globalThis.fetch = realFetch
    }
  })
})

describe('comparaison avec les originaux', () => {
  it('associe les titres malgré « (Remastered) », accents et ponctuation', async () => {
    const { matchTracks } = await import('../src/lib/reference')
    const side = [
      { position: 'A1', side: 'A', numberOnSide: 1, title: 'One More Time', artist: '', duration: 320 },
      { position: 'A2', side: 'A', numberOnSide: 2, title: 'Aérodynamic', artist: '', duration: 212 },
      { position: 'A3', side: 'A', numberOnSide: 3, title: 'Titre inconnu', artist: '', duration: 300 },
    ]
    const ref = [
      { title: 'Aerodynamic (2001 Remaster)', durationMs: 212547 },
      { title: 'One More Time', durationMs: 320357 },
      { title: 'Digital Love', durationMs: 301373 },
    ]
    expect(matchTracks(side, ref).map((r) => r?.title ?? null)).toEqual(['One More Time', 'Aerodynamic (2001 Remaster)', null])
  })
  it('écarte un extrait retrouvé dans le désordre', async () => {
    const { consistent } = await import('../src/lib/reference')
    const a = (time: number, score: number) => ({ time, length: 30, score })
    // la piste 2 « trouvée » avant la piste 1 : contradiction, on garde la plus sûre
    expect(consistent([a(100, 0.7), a(40, 0.45), a(400, 0.6)]).map((x) => x?.time ?? null)).toEqual([100, null, 400])
  })
  it('les repères empêchent une coupe au mauvais endroit', () => {
    // deux creux possibles (50 s et 80 s) ; les durées Discogs (fausses) pointent vers 50 s,
    // mais l'extrait de la piste 1 est entendu à 55–85 s : la seule coupe possible est après.
    const env = synth([['n', 2], ['m', 48], ['n', 1.5], ['m', 30], ['n', 1.5], ['m', 60], ['n', 3]])
    const durs = [50, 92]
    const sans = detect(env, durs, DEFAULT_SETTINGS)
    expect(Math.abs(sans.cuts[0].time - 51.1)).toBeLessThan(1)
    const avec = detect(env, durs, DEFAULT_SETTINGS, [{ time: 52, length: 28 }, { time: 90, length: 30 }])
    expect(Math.abs(avec.cuts[0].time - 82.6)).toBeLessThan(1)
    expect(avec.cuts[0].confident).toBe(true)
  })
})

describe('algorithme : cas difficiles', () => {
  const sr = 8000
  /** génère un signal par morceaux : f(t local, durée) → échantillon */
  function build(parts: [number, (t: number, d: number) => number][]) {
    const total = parts.reduce((a, p) => a + p[0], 0)
    const x = new Float32Array(Math.round(total * sr))
    let i = 0
    for (const [d, f] of parts) for (let j = 0; j < Math.round(d * sr); j++, i++) x[i] = f(j / sr, d)
    return x
  }
  let seed = 21
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 2 - 1
  const chord =
    (freqs: number[], amp = 0.12, noise = 0.003) =>
    (t: number) =>
      freqs.reduce((a, f) => a + amp * Math.sin(2 * Math.PI * f * t), 0) + noise * rnd()
  const hiss = (amp: number) => () => amp * rnd()

  it('enchaînement sans aucun silence (changement d’harmonie seulement)', async () => {
    const { chroma } = await import('../src/lib/fingerprint')
    const doM = chord([261.6, 329.6, 392])
    const faM = chord([370, 466.2, 554.4]) // fa# majeur : aucune note commune
    const x = build([
      [2, hiss(0.002)],
      [40, doM],
      [3, (t) => doM(t) * (1 - t / 3) + faM(t) * (t / 3)], // fondu enchaîné à volume constant
      [40, faM],
      [3, hiss(0.002)],
    ])
    const env = computeEnvelope([x], sr)
    const extra = { pcm: x, sr, chroma: chroma(x, sr) }
    const sans = detect(env, [null, null], DEFAULT_SETTINGS)
    const avec = detect(env, [null, null], DEFAULT_SETTINGS, [], extra)
    // vraie transition : 42 → 45 s (milieu 43,5)
    expect(sans.cuts.length === 0 || Math.abs(sans.cuts[0].time - 43.5) > 3).toBe(true)
    expect(Math.abs(avec.cuts[0].time - 43.5)).toBeLessThan(2.5)
  })

  it('souffle du sillon vide ≠ passage calme de la musique (même volume)', () => {
    const music = chord([220, 277, 330])
    const calme = chord([220, 277, 330], 0.0012, 0.0002) // passage très doux (plus doux que le souffle !), mais avec des notes
    const x = build([
      [2, hiss(0.004)],
      [30, music],
      [2, calme], // piège : calme musical au milieu du morceau
      [30, music],
      [2, hiss(0.004)], // vrai blanc entre deux morceaux : souffle, pas de notes
      [50, music],
      [3, hiss(0.004)],
    ])
    const env = computeEnvelope([x], sr)
    const d = detect(env, [null, null], DEFAULT_SETTINGS, [], { pcm: x, sr })
    // sans l'analyse du souffle, le piège (32–34 s) est choisi
    const naif = detect(env, [null, null], DEFAULT_SETTINGS)
    expect(naif.cuts[0].time).toBeLessThan(40)
    // le vrai blanc va de 64 à 66 s
    expect(d.cuts[0].time).toBeGreaterThan(64)
    expect(d.cuts[0].time).toBeLessThan(66.1)
  })

  it('la coupe ne mange jamais la première note de la piste suivante', () => {
    const music = chord([196, 247, 294])
    const x = build([
      [2, hiss(0.002)],
      [40, (t, d) => music(t) * Math.min(1, Math.max(0.005, (d - t) / 5))], // fondu de sortie
      [40, music], // attaque immédiate à 42,000 s
      [3, hiss(0.002)],
    ])
    const env = computeEnvelope([x], sr)
    const d = detect(env, [40, 40], DEFAULT_SETTINGS, [], { pcm: x, sr })
    expect(d.cuts[0].time).toBeLessThan(42)
    expect(d.cuts[0].time).toBeGreaterThan(41.6)
  })

  it('vitesse de la platine mesurée : durées corrigées', () => {
    // platine 3 % trop lente : tout dure 3 % de plus que sur Discogs
    const env = synth([['n', 2], ['m', 103], ['n', 1], ['m', 51.5], ['n', 1], ['m', 77.25], ['n', 3]])
    const d = detect(env, [100, 50, 75], DEFAULT_SETTINGS, [], { speed: 1.03 })
    expect(Math.abs(d.cuts[0].time - 105.6)).toBeLessThan(0.6)
    expect(Math.abs(d.cuts[1].time - 158.1)).toBeLessThan(0.6)
  })
})

describe('disque entier', () => {
  it('un fichier, deux faces : trouve le moment où le disque a été retourné', async () => {
    const { findSideSplit } = await import('../src/lib/detect')
    const sr = 8000
    let seed = 5
    const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 2 - 1
    const parts: [number, (t: number) => number][] = [
      [3, () => 0.002 * rnd()],
      [180, (t) => 0.3 * Math.sin(2 * Math.PI * 220 * t) + 0.02 * rnd()], // face A (avec ses blancs internes)
      [1.5, () => 0.002 * rnd()],
      [200, (t) => 0.3 * Math.sin(2 * Math.PI * 330 * t) + 0.02 * rnd()],
      // sillon de fin : souffle + clic à chaque tour (1,8 s à 33 tours)
      [7, (t) => 0.003 * rnd() + (t % 1.8 < 0.004 ? 0.4 : 0)],
      [3, () => 0], // bras levé, disque retourné
      [0.05, () => 0.6 * rnd()], // pose du diamant
      [4, () => 0.003 * rnd()], // sillon d'entrée
      [150, (t) => 0.3 * Math.sin(2 * Math.PI * 262 * t) + 0.02 * rnd()], // face B
      [1.5, () => 0.002 * rnd()],
      [160, (t) => 0.3 * Math.sin(2 * Math.PI * 196 * t) + 0.02 * rnd()],
      [5, () => 0.003 * rnd()],
    ]
    const total = parts.reduce((a, p) => a + p[0], 0)
    const x = new Float32Array(Math.round(total * sr))
    let i = 0
    for (const [d, f] of parts) for (let j = 0; j < Math.round(d * sr); j++, i++) x[i] = f(j / sr)
    const env = computeEnvelope([x], sr)
    // le disque est retourné entre 384,5 s (fin de la face A) et 399,05 s (début de la face B)
    const at = findSideSplit(env, DEFAULT_SETTINGS, 380 / 690)
    expect(at).toBeGreaterThan(384.5)
    expect(at).toBeLessThan(399.05)
    // et chaque face, découpée à cet endroit, garde toutes ses pistes
    const sideA = detect({ db: env.db.subarray(0, Math.round(at / env.hop)), hop: env.hop }, [180, 200], DEFAULT_SETTINGS)
    expect(Math.abs(sideA.cuts[0].time - 184.1)).toBeLessThan(0.6)
    expect(sideA.end).toBeLessThan(386.5)
  })

  it('numéro de piste juste même avec des copies des faces (bug « 0/9 »)', async () => {
    const { trackNumberOnDisc } = await import('../src/lib/export')
    const tr = (p: string) => ({ position: p, side: p[0], numberOnSide: Number(p.slice(1)), title: p, artist: '', duration: 1 })
    const sides = [
      { letter: 'A', disc: 1, tracks: [tr('A1'), tr('A2')] },
      { letter: 'B', disc: 1, tracks: [tr('B1'), tr('B2'), tr('B3')] },
      { letter: 'C', disc: 2, tracks: [tr('C1')] },
    ]
    const copieB = { ...sides[1], tracks: sides[1].tracks.map((t) => ({ ...t })) }
    expect(trackNumberOnDisc(sides, copieB, copieB.tracks[1])).toEqual({ n: 4, total: 5 })
  })
})

describe('silence numérique pendant le retournement', () => {
  it('le souffle du sillon de fin n’est pas pris pour de la musique', () => {
    // face : musique, sillon de fin (souffle), puis silence numérique (pause de l'enregistrement)
    const env = synth([['n', 3], ['m', 120], ['n', 1.5], ['m', 100], ['n', 8]])
    const zeros = new Float32Array(Math.round(4 / env.hop)).fill(-180)
    const db = new Float32Array(env.db.length + zeros.length)
    db.set(env.db)
    db.set(zeros, env.db.length)
    const d = detect({ db, hop: env.hop }, [120, 100], DEFAULT_SETTINGS)
    expect(Math.abs(d.start - 2.7)).toBeLessThan(0.3)
    expect(d.end).toBeLessThan(226) // musique jusqu'à 224,5 s + 1 s de marge
  })
})
