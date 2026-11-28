import { readFileSync } from 'node:fs'
import { beforeAll, describe, expect, it } from 'vitest'
import { ID3Writer } from 'browser-id3-writer'
import { readAudio, setWasmSource, writeAudio } from '../src/lib/tags/engine'
import { emptyValues, mergeProperties, readValues } from '../src/lib/tags/values'
import { albumFields, albumTracks, type AlbumTrack } from '../src/lib/tags/album'
import { assign, matchFiles, numberFromName, similarity } from '../src/lib/tags/match'
import { groupByFolder, isAudio, type AudioItem } from '../src/lib/tags/access'
import type { Release } from '../src/lib/discogs'

const fixture = (name: string) => new Uint8Array(readFileSync(new URL(`./fixtures/${name}`, import.meta.url)))
beforeAll(() => {
  setWasmSource(async () => readFileSync(new URL('../node_modules/taglib-wasm/dist/taglib-web.wasm', import.meta.url)))
})

const wanted = {
  ...emptyValues(),
  title: 'Été œ 日本',
  artist: 'Artiste',
  albumArtist: 'Artiste de l’album',
  album: 'Album',
  date: '2001',
  genre: 'House',
  track: '3',
  trackTotal: '14',
  disc: '1',
  discTotal: '2',
  label: 'Label',
  catalogNumber: 'CAT-1',
  barcode: '0724384960650',
  isrc: 'GBDUW0000053',
  compilation: '1',
  mbReleaseId: '11111111-2222-3333-4444-555555555555',
}
// image JPEG minimale : TagLib la stocke sans la décoder
const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, ...new Array(200).fill(0), 0xff, 0xd9])

describe('écriture des tags', () => {
  for (const ext of ['mp3', 'flac', 'm4a', 'ogg', 'opus', 'wav']) {
    it(`écrit puis relit tous les champs : ${ext}`, async () => {
      const source = fixture(`tag-sample.${ext}`)
      const before = await readAudio(source)
      const out = await writeAudio(source, wanted, jpeg)
      const after = await readAudio(out.bytes)
      expect(after.values).toEqual(wanted)
      expect(after.duration).toBeCloseTo(before.duration, 0)
      // WAV et Opus : la bibliothèque ne sait pas y intégrer une pochette, et le dit
      expect(out.coverEmbedded).toBe(!['wav', 'opus'].includes(ext))
      expect(after.hasCover).toBe(out.coverEmbedded)
    })
  }

  it('un champ vide ne change rien et les autres tags sont conservés', async () => {
    const mp3 = fixture('tag-sample.mp3')
    const w = new ID3Writer(mp3.buffer.slice(0) as ArrayBuffer)
    w.setFrame('TIT2', 'Ancien')
      .setFrame('TALB', 'Vieil album')
      .setFrame('TCOM', ['Compositeur'])
      .setFrame('TRCK', '5/10')
      .setFrame('COMM', { description: '', text: 'Garde-moi' })
    w.addTag()
    const tagged = new Uint8Array(await w.getBlob().arrayBuffer())

    const out = await writeAudio(tagged, { ...emptyValues(), title: 'Nouveau', track: '7' })
    const after = (await readAudio(out.bytes)).values
    expect(after.title).toBe('Nouveau')
    expect(after.album).toBe('Vieil album')
    expect([after.track, after.trackTotal]).toEqual(['7', '10'])
    const text = Buffer.from(out.bytes).toString('latin1')
    expect(text).toContain('TCOM')
    expect(text).toContain('COMM')
  })

  it('refuse un fichier qui n’est pas de l’audio', async () => {
    await expect(writeAudio(new Uint8Array(4000), wanted)).rejects.toThrow()
  })

  it('lit les numéros « 3/14 » et retire le tri devenu faux', () => {
    expect(readValues({ trackNumber: ['03/14'] })).toMatchObject({ track: '3', trackTotal: '14' })
    const merged = mergeProperties({ artist: ['A'], artistSort: ['A, The'], comment: ['c'] }, { ...emptyValues(), artist: 'B' })
    expect(merged).toEqual({ artist: ['B'], comment: ['c'] })
  })
})

const release = (positions: string[], extra: Partial<Release> = {}): Release => ({
  id: 1,
  title: 'Disque',
  year: 2001,
  artists: [{ name: 'Groupe (2)' }],
  tracklist: positions.map((position, i) => ({ position, type_: 'track', title: `Morceau ${i + 1}`, duration: '3:00' })),
  ...extra,
})

describe('pistes de l’album', () => {
  const numbers = (r: Release) => albumTracks(r).map((t) => `${t.disc}-${t.number}/${t.trackTotal}`)

  it('vinyle : la numérotation continue d’une face à l’autre', () => {
    expect(numbers(release(['A1', 'A2', 'B1', 'C1', 'D1']))).toEqual(['1-1/3', '1-2/3', '1-3/3', '2-1/2', '2-2/2'])
  })
  it('CD « 1-01 » et suites qui repartent à 1', () => {
    expect(numbers(release(['1-1', '1-2', '2-1']))).toEqual(['1-1/2', '1-2/2', '2-1/1'])
    expect(numbers(release(['1', '2', '1']))).toEqual(['1-1/2', '1-2/2', '2-1/1'])
  })
  it('champs communs : compilation, référence absente, code-barres nettoyé', () => {
    const r = release(['1'], {
      artists: [{ name: 'Various' }],
      labels: [{ name: 'Label (3)', catno: 'none' }],
      identifiers: [{ type: 'Barcode', value: '7 24384 96065 0' }],
      styles: ['House'],
    })
    expect(albumFields(r, albumTracks(r))).toMatchObject({
      albumArtist: 'Various Artists',
      compilation: '1',
      label: 'Label',
      catalogNumber: '',
      barcode: '724384960650',
      genre: 'House',
      discTotal: '1',
      date: '2001',
    })
  })
})

const track = (number: number, title: string, duration: number): AlbumTrack => ({
  disc: 1,
  number,
  trackTotal: 4,
  title,
  artist: 'G',
  duration,
  isrc: '',
})
const tracks = [track(1, 'One More Time', 320), track(2, 'Aerodynamic', 212), track(3, 'Digital Love', 301), track(4, 'Harder, Better, Faster, Stronger', 224)]
const clue = (name: string, duration = 0, title = '') => ({ name, title, duration, track: '', disc: '' })

describe('correspondance fichiers ↔ pistes', () => {
  it('retrouve les pistes dans le désordre d’après le nom des fichiers', () => {
    const m = matchFiles([clue('Groupe - Digital Love.mp3', 300), clue('01 one_more_time.flac', 321), clue('harder better faster stronger.mp3')], tracks)
    expect(m.map((x) => x.track)).toEqual([2, 0, 3])
    expect(m.every((x) => x.sure)).toBe(true)
  })
  it('noms sans titre : durée et numéro suffisent', () => {
    const m = matchFiles([clue('Track 02.wav', 212), clue('Track 01.wav', 320)], tracks)
    expect(m.map((x) => x.track)).toEqual([1, 0])
    expect(m[0].sure).toBe(true)
  })
  it('un numéro seul est proposé mais à vérifier', () => {
    expect(matchFiles([clue('03.mp3')], tracks)).toEqual([{ track: 2, sure: false }])
  })
  it('un fichier étranger à l’album n’est pas associé', () => {
    expect(matchFiles([clue('Bohemian Rhapsody.mp3', 355)], tracks)[0].track).toBe(-1)
  })
  it('deux fichiers ne reçoivent jamais la même piste', () => {
    const m = matchFiles([clue('Aerodynamic.mp3', 212), clue('Aerodynamic (copie).mp3', 212)], tracks)
    expect(new Set(m.map((x) => x.track)).size).toBe(2)
  })
  it('choix global et utilitaires', () => {
    expect(assign([[0.9, 0.8], [0.9, 0.1]])).toEqual([1, 0])
    expect(numberFromName('2-05 Titre.mp3')).toEqual({ disc: 2, track: 5 })
    expect(numberFromName('1999.mp3')).toEqual({ disc: null, track: null })
    expect(similarity('Été Indien', 'ete indien')).toBe(1)
  })
})

describe('choix des fichiers', () => {
  it('reconnaît les formats pris en charge', () => {
    expect(['a.MP3', 'b.flac', 'c.jpg', '._d.mp3'].map(isAudio)).toEqual([true, true, false, false])
  })
  it('range par dossier et réunit les sous-dossiers CD1, CD2', () => {
    const item = (dir: string, name: string) => ({ id: dir + name, dir, name }) as AudioItem
    const g = groupByFolder([item('M/Album/CD2', '01.mp3'), item('M/Album/CD1', '01.mp3'), item('M/Autre', '10.mp3'), item('M/Autre', '2.mp3')])
    expect(g.map((x) => x.dir)).toEqual(['M/Album', 'M/Autre'])
    expect(g[0].items.map((x) => x.dir)).toEqual(['M/Album/CD1', 'M/Album/CD2'])
    expect(g[1].items.map((x) => x.name)).toEqual(['2.mp3', '10.mp3'])
  })
})
