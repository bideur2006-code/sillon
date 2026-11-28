// Fiche d'album (Discogs / MusicBrainz) → liste de pistes à plat et champs communs à l'album.

import { cleanArtist, joinArtists, type DiscogsTrack, type Release } from '../discogs'
import { buildSides, flatten, parseDuration } from '../tracklist'

export interface AlbumTrack {
  disc: number
  number: number
  trackTotal: number
  title: string
  artist: string
  /** secondes, null si inconnue */
  duration: number | null
  isrc: string
}

export interface AlbumFields {
  albumArtist: string
  album: string
  date: string
  genre: string
  label: string
  catalogNumber: string
  barcode: string
  discTotal: string
  compilation: string
  mbReleaseId: string
}

type Raw = Omit<AlbumTrack, 'trackTotal'>

/**
 * Numéros de disque et de piste. Trois écritures possibles :
 * vinyle « A1…B4 » (numéro continu sur le disque), « 2-05 » (disque-piste),
 * ou simple suite 1, 2, 3… (un retour à 1 = disque suivant).
 */
export function albumTracks(release: Release): AlbumTrack[] {
  const albumArtist = joinArtists(release.artists)
  const list = flatten(release.tracklist).filter((t) => t.title)
  const make = (t: DiscogsTrack, i: number, disc: number, number: number): Raw => ({
    disc,
    number,
    title: t.title,
    artist: joinArtists(t.artists) || albumArtist,
    duration: parseDuration(t.duration),
    isrc: t.isrc ?? release.mbTracks?.[i]?.isrc ?? '',
  })

  let raw: Raw[]
  if (list.every((t) => t.disc)) {
    const counts = new Map<number, number>()
    raw = list.map((t, i) => {
      const n = (counts.get(t.disc!) ?? 0) + 1
      counts.set(t.disc!, n)
      return make(t, i, t.disc!, n)
    })
  } else if (list.every((t) => /^[A-Z]{1,2}\s*[-.]?\s*\d{0,2}$/i.test(t.position.trim()))) {
    // vinyle ou cassette : toutes les faces d'un disque se suivent
    const counts = new Map<number, number>()
    raw = buildSides(release).flatMap((side) =>
      side.tracks.map((tr) => {
        const n = (counts.get(side.disc) ?? 0) + 1
        counts.set(side.disc, n)
        return { disc: side.disc, number: n, title: tr.title, artist: tr.artist, duration: tr.duration, isrc: '' }
      }),
    )
  } else {
    let disc = 1
    let number = 0
    let previous = 0
    let previousDisc = ''
    raw = list.map((t, i) => {
      const pos = t.position.trim()
      const pair = pos.match(/^(?:(?:CD|DVD|BD)\s*)?(\d+)\s*[-.:]\s*(\d+)/i)
      if (pair) {
        if (previousDisc && pair[1] !== previousDisc) {
          disc++
          number = 0
        }
        previousDisc = pair[1]
      } else {
        const plain = Number(pos.match(/^\d+$/)?.[0] ?? 0)
        if (plain && plain <= previous) {
          disc++
          number = 0
        }
        if (plain) previous = plain
      }
      return make(t, i, disc, ++number)
    })
  }

  const totals = new Map<number, number>()
  for (const t of raw) totals.set(t.disc, (totals.get(t.disc) ?? 0) + 1)
  return raw.map((t) => ({ ...t, trackTotal: totals.get(t.disc)! }))
}

export function albumFields(release: Release, tracks: AlbumTrack[]): AlbumFields {
  let albumArtist = joinArtists(release.artists)
  const various = /^(various|various artists)$/i.test(albumArtist)
  if (various) albumArtist = 'Various Artists'
  const label = release.labels?.[0]
  const catno = label?.catno ?? ''
  const barcode = release.identifiers?.find((i) => i.type === 'Barcode')?.value ?? ''
  return {
    albumArtist,
    album: release.title,
    date: release.year ? String(release.year) : '',
    genre: release.styles?.[0] ?? release.genres?.[0] ?? '',
    label: label ? cleanArtist(label.name) : '',
    catalogNumber: /^(none|\[none\])$/i.test(catno) ? '' : catno,
    barcode: barcode.replace(/[^\d]/g, ''),
    discTotal: String(Math.max(1, ...tracks.map((t) => t.disc))),
    compilation: various ? '1' : '',
    mbReleaseId: release.mbid ?? '',
  }
}
