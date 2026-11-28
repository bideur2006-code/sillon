<script lang="ts">
  import CutEditor from './lib/CutEditor.svelte'
  import { Player, decodeForAnalysis, ANALYSIS_RATE } from './lib/audio'
  import { indexMp3 } from './lib/mp3'
  import { computeEnvelope, detect, findSideSplit, DEFAULT_SETTINGS, type DetectSettings } from './lib/detect'
  import {
    search as discogsSearch,
    getRelease,
    releaseFromMaster,
    parseDiscogsUrl,
    vinylVersions,
    fetchCover,
    joinArtists,
    hasToken,
    DiscogsError,
    type SearchResult,
    type Release,
  } from './lib/discogs'
  import { searchVinyl, releaseFromMb, parseMbUrl } from './lib/musicbrainz'
  import { chroma } from './lib/fingerprint'
  import { findAppleAlbum, matchTracks, anchorTracks, turntableSpeed, type Anchor, type RefAlbum } from './lib/reference'
  import { coverOptions, fetchImage, normalizeImage, type CoverOption } from './lib/cover'
  import { buildSides, discCount, fillDurations, shiftBoundary, type Side } from './lib/tracklist'
  import { buildFiles, buildZip, download, trackFileNames, albumFolder, zipName, type AlbumInfo } from './lib/export'
  import { folderSupported, pickFolder, savedFolder, type Folder } from './lib/folder'
  import { onMount } from 'svelte'
  import { Recording, sliceRecording, naturalSort, type Mode, type PartView } from './lib/session'
  import { t, i18n, setLang, type Key } from './lib/i18n.svelte'

  // ---------- navigation ----------
  /** découpe d'un vinyle ou mode Tags (chargé à la première ouverture, puis gardé en mémoire) */
  let tool = $state<'cut' | 'tags'>('cut')
  let tagsModule = $state.raw<Promise<typeof import('./lib/TagsMode.svelte')> | null>(null)
  function showTool(next: 'cut' | 'tags') {
    tool = next
    if (next === 'tags') {
      recordings.forEach((r) => r.player.stop())
      tagsModule ??= import('./lib/TagsMode.svelte')
    }
  }

  let step = $state(1)
  const steps: Key[] = ['sFile', 'sAlbum', 'sSide', 'sCuts', 'sExport']

  // ---------- 1. fichiers ----------
  let mode = $state<Mode>('side')
  /** fichiers chargés (classe Recording : leurs gros tableaux ne sont pas rendus réactifs) */
  let recordings = $state.raw<Recording[]>([])
  let fileError = $state('')
  let dragOver = $state(false)
  const filesNeeded = $derived(mode === 'disc2' ? 2 : 1)
  const filesOk = $derived(recordings.length === filesNeeded)

  // ---------- 2. album ----------
  let query = $state('')
  let urlInput = $state('')
  let pasteMode = $state(false)
  interface Hit {
    key: string
    title: string
    sub: string
    sub2?: string
    thumb?: string
    discogsId?: number
    mbid?: string
  }
  let results = $state<Hit[]>([])
  let searched = $state(false)
  let busy = $state('')
  let discogsError = $state('')
  let release = $state.raw<Release | null>(null)
  let sides = $state<Side[]>([])

  let album = $state<AlbumInfo>({ artist: '', album: '', discs: 1 })
  let coverUrl = $state('')
  let coverSource = $state('')
  let coverPicker = $state(false)
  let coverBusy = $state('')
  let coverError = $state('')
  let coverInput: HTMLInputElement | undefined = $state()

  // ---------- 3/4. faces à découper ----------
  interface Part {
    side: Side
    /** indice du fichier */
    rec: number
    /** morceau du fichier correspondant à la face (s) */
    from: number
    to: number
    view: PartView | null
    bounds: { start: number; end: number }
    cuts: { time: number; confident: boolean }[]
    candidates: number[]
    autoPoints: number[]
    anchors: (Anchor | null)[]
    detected: boolean
    userEdited: boolean
    pendingAnchors: boolean
    selected: number
    ref: { status: 'idle' | 'searching' | 'done' | 'none'; done: number; total: number }
    lookingDur: boolean
    durationsNote: string
  }
  let parts = $state<Part[]>([])
  let activePart = $state(0)
  /** un fichier pour deux faces : instant où le disque a été retourné */
  let splitAt = $state<number | null>(null)
  let splitInput = $state('')
  let partsToken = $state(0)
  let settings = $state<DetectSettings>({ ...DEFAULT_SETTINGS })
  let refAlbum = $state.raw<RefAlbum | null>(null)
  let refAlbumPromise: Promise<RefAlbum | null> | null = null

  let exporting = $state(false)
  let exportDone = $state(false)
  // dossier de travail : les morceaux y sont rangés directement (Artiste/Album/01 - Titre.mp3)
  let folder = $state.raw<Folder | null>(null)
  let saveProgress = $state<{ done: number; total: number } | null>(null)
  let saveResult = $state<{ count: number; replaced: number; where: string } | null>(null)
  let saveError = $state('')
  const canFolder = folderSupported()
  onMount(() => {
    savedFolder().then((f) => (folder = f))
  })

  const allDetected = $derived(parts.length > 0 && parts.every((p) => p.detected))
  /** Étape la plus loin accessible */
  const reachable = $derived(!filesOk ? 1 : !release ? 2 : !parts.length ? 3 : !allDetected ? 4 : 5)
  const doubtfulCount = $derived(parts.reduce((a, p) => a + p.cuts.filter((c) => !c.confident).length, 0))

  function go(n: number) {
    if (n <= reachable) {
      step = n
      window.scrollTo({ top: 0, behavior: 'smooth' })
    }
  }

  // ---------- 1. fichiers ----------
  function setMode(m: Mode) {
    if (m === mode) return
    mode = m
    if (m !== 'disc2' && recordings.length > 1) {
      recordings.slice(1).forEach(dispose)
      recordings = recordings.slice(0, 1)
    }
    resetParts()
  }

  function dispose(r: Recording) {
    r.player.destroy()
    URL.revokeObjectURL(r.url)
  }

  async function addFiles(list: File[]) {
    fileError = ''
    exportDone = false
    if (!list.length) return
    const sorted = [...list].sort((a, b) => naturalSort(a.name, b.name))
    const loaded: { rec: Recording; bytes: ArrayBuffer }[] = []
    for (const f of sorted.slice(0, filesNeeded)) {
      try {
        const bytes = await f.arrayBuffer()
        const idx = indexMp3(bytes)
        const url = URL.createObjectURL(f)
        loaded.push({ rec: new Recording(f.name, url, idx, new Player(url, idx)), bytes })
      } catch {
        fileError = `${f.name} : ${t('notMp3')}`
      }
    }
    if (!loaded.length) return
    let next: Recording[]
    if (mode === 'disc2') {
      next = [...recordings, ...loaded.map((l) => l.rec)]
      while (next.length > 2) dispose(next.shift()!)
    } else {
      recordings.forEach(dispose)
      next = [loaded[0].rec]
    }
    recordings = next
    resetParts()
    // analyse en arrière-plan : enveloppe (coupes) + empreinte musicale (comparaison)
    for (const { rec, bytes } of loaded) {
      decodeForAnalysis(bytes, rec.mp3.duration)
        .then((p) => {
          rec.pcm = p
          rec.env = computeEnvelope([p], ANALYSIS_RATE)
          recordings = [...recordings]
          setTimeout(() => {
            rec.chroma = chroma(p, ANALYSIS_RATE)
            recordings = [...recordings]
          })
        })
        .catch(() => {
          rec.error = true
          recordings = [...recordings]
        })
    }
    if (!query && !release) query = queryFromFileName(loaded[0].rec.name)
    // tous les fichiers sont là → étape suivante (album déjà choisi : directement le choix de la face)
    if (recordings.length === filesNeeded) step = release ? 3 : 2
  }

  function removeFile(i: number) {
    dispose(recordings[i])
    recordings = recordings.filter((_, k) => k !== i)
    resetParts()
  }

  function swapFiles() {
    if (recordings.length === 2) {
      recordings = [recordings[1], recordings[0]]
      resetParts()
    }
  }

  function queryFromFileName(name: string) {
    return name
      .replace(/\.[^.]+$/, '')
      .replace(/[_.]+/g, ' ')
      .replace(/\b(face|side|cote|côté)\s*[a-h]\b/gi, '')
      .replace(/\b(disc|disque|cd|lp|d)\s*\d\b/gi, '')
      .replace(/\s*-\s*$/, '')
      .replace(/\s+/g, ' ')
      .trim()
  }

  function onDrop(e: DragEvent) {
    e.preventDefault()
    dragOver = false
    addFiles([...(e.dataTransfer?.files ?? [])])
  }

  // ---------- 2. Discogs ----------
  function showError(e: unknown) {
    const map: Record<string, Key> = {
      'rate-limit': 'errRateLimit',
      'not-found': 'errNotFound',
      auth: 'errAuth',
      network: 'errNetwork',
      'no-token': 'noToken',
    }
    const code = e instanceof DiscogsError ? e.code : e instanceof Error ? e.message : ''
    discogsError = map[code] ? t(map[code]) : String(e)
  }

  async function doSearch() {
    if (!query.trim()) return
    discogsError = ''
    busy = 'search'
    try {
      if (hasToken()) {
        results = (await discogsSearch(query)).map((r: SearchResult) => ({
          key: `d${r.id}`,
          title: r.title,
          sub: [r.year, r.country, r.format?.slice(0, 3).join(', ')].filter(Boolean).join(' · '),
          sub2: [r.label?.[0], r.catno].filter(Boolean).join(' · '),
          thumb: r.thumb,
          discogsId: r.id,
        }))
      } else {
        // sans token Discogs : MusicBrainz sert d'index, la fiche Discogs liée est chargée ensuite
        results = (await searchVinyl(query)).map((r) => ({
          key: r.mbid,
          title: r.title,
          sub: [r.year, r.country, r.formats].filter(Boolean).join(' · '),
          sub2: [r.label, r.catno].filter(Boolean).join(' · '),
          thumb: r.thumb,
          mbid: r.mbid,
        }))
      }
      searched = true
    } catch (e) {
      showError(e)
    } finally {
      busy = ''
    }
  }

  async function openUrl() {
    discogsError = ''
    const mbid = parseMbUrl(urlInput)
    const p = mbid ? null : parseDiscogsUrl(urlInput)
    if (!mbid && !p) {
      discogsError = t('badUrl')
      return
    }
    busy = 'release'
    try {
      await selectRelease(mbid ? await releaseFromMb(mbid) : p!.type === 'master' ? await releaseFromMaster(p!.id) : await getRelease(p!.id))
    } catch (e) {
      showError(e)
    } finally {
      busy = ''
    }
  }

  async function pickResult(r: Hit) {
    discogsError = ''
    busy = `r${r.key}`
    try {
      await selectRelease(r.discogsId ? await getRelease(r.discogsId) : await releaseFromMb(r.mbid!))
    } catch (e) {
      showError(e)
    } finally {
      busy = ''
    }
  }

  async function selectRelease(r: Release) {
    release = r
    sides = buildSides(r)
    resetParts()
    refAlbum = null
    refAlbumPromise = null
    exportDone = false
    album = {
      artist: joinArtists(r.artists),
      album: r.title,
      year: r.year || undefined,
      genre: r.styles?.[0] ?? r.genres?.[0],
      discs: discCount(sides),
      cover: null,
    }
    if (coverUrl) URL.revokeObjectURL(coverUrl)
    coverUrl = ''
    coverSource = ''
    coverPicker = false
    step = 3
    const cover = await fetchCover(r)
    if (cover && release === r) setCover(cover.bytes, r.source === 'musicbrainz' || r.coverCandidates?.includes(cover.url) ? 'Cover Art Archive' : 'Discogs')
  }

  function setCover(bytes: ArrayBuffer | null, source = '') {
    coverSource = source
    if (coverUrl) URL.revokeObjectURL(coverUrl)
    album.cover = bytes
    coverUrl = bytes ? URL.createObjectURL(new Blob([bytes])) : ''
  }

  // ---------- 3. face(s) ----------
  const discs = $derived([...new Set(sides.map((s) => s.disc))].sort((a, b) => a - b))
  const sidesOfDisc = (d: number) => sides.filter((s) => s.disc === d)

  function resetParts() {
    partsToken++
    parts = []
    activePart = 0
    splitAt = null
    exportDone = false
  }

  function newPart(s: Side, rec: number, from: number, to: number): Part {
    const side = { ...s, tracks: s.tracks.map((tr) => ({ ...tr })) } // copie : titres modifiables sans toucher à la fiche
    const missing = side.tracks.some((tr) => tr.duration === null)
    return {
      side,
      rec,
      from,
      to,
      view: null,
      bounds: { start: 0, end: 0 },
      cuts: [],
      candidates: [],
      autoPoints: [],
      anchors: [],
      detected: false,
      userEdited: false,
      pendingAnchors: false,
      selected: 1,
      ref: { status: 'idle', done: 0, total: 0 },
      lookingDur: missing && !!release?.master_id,
      durationsNote: missing && !release?.master_id ? t('durNone') : '',
    }
  }

  function setupParts(list: Side[]) {
    resetParts()
    const token = partsToken
    if (mode === 'disc2') {
      parts = list.slice(0, recordings.length).map((s, i) => newPart(s, i, 0, recordings[i].mp3.duration))
    } else {
      const d = recordings[0].mp3.duration
      parts = list.map((s) => newPart(s, 0, 0, d))
    }
    step = 4
    // durées absentes : recherche dans les autres éditions
    parts.forEach(async (p, i) => {
      if (!p.lookingDur) return
      parts[i].durationsNote = t('lookingDurations')
      const copy = $state.snapshot(p.side) as Side
      const found = await durationsFromOtherPressings(copy, release!)
      if (token !== partsToken) return
      parts[i].side = copy
      parts[i].durationsNote = found ? t('durFrom') : t('durNone')
      parts[i].lookingDur = false
    })
  }

  async function durationsFromOtherPressings(target: Side, r: Release): Promise<boolean> {
    try {
      const ids = await vinylVersions(r.master_id!)
      for (const id of ids) {
        if (id === r.id) continue
        const other = await getRelease(id)
        if (fillDurations(target, buildSides(other))) return true
      }
    } catch {
      /* on retombe sur la détection par silences */
    }
    return false
  }

  function shift(b: number, dir: -1 | 1) {
    sides = shiftBoundary(sides, b, dir)
  }

  // ---------- un fichier, deux faces : où le disque a été retourné ----------
  $effect(() => {
    if (mode !== 'disc1' || parts.length < 2 || splitAt !== null) return
    const rec = recordings[0]
    if (!rec?.env) return
    const lens = parts.map((p) => p.side.tracks.reduce((a, tr) => a + (tr.duration ?? 0), 0))
    const known = parts.every((p) => p.side.tracks.every((tr) => tr.duration !== null))
    const ratio = known && lens[0] + lens[1] > 0 ? lens[0] / (lens[0] + lens[1]) : null
    applySplit(findSideSplit(rec.env, settings, ratio))
  })

  function applySplit(at: number) {
    const d = recordings[0]?.mp3.duration ?? 0
    at = Math.min(d - 10, Math.max(10, at))
    splitAt = at
    splitInput = fmt(at, 0)
    if (parts.length < 2) return
    parts[0].to = at
    parts[1].from = at
    for (const p of parts.slice(0, 2)) {
      p.view = null
      p.detected = false
      p.userEdited = false
      p.anchors = []
      p.ref = { status: 'idle', done: 0, total: 0 }
    }
  }

  function applySplitInput() {
    const m = splitInput.trim().match(/^(\d+):(\d{1,2}(?:[.,]\d+)?)$/)
    const s = m ? Number(m[1]) * 60 + Number(m[2].replace(',', '.')) : Number(splitInput.replace(',', '.'))
    if (isFinite(s) && s > 0) applySplit(s)
  }

  // découpe de l'analyse de chaque fichier en faces
  $effect(() => {
    if (mode === 'disc1' && parts.length >= 2 && splitAt === null) return
    parts.forEach((p, i) => {
      const rec = recordings[p.rec]
      if (!p.view && rec?.ready) parts[i].view = sliceRecording(rec, p.from, p.to)
    })
  })

  // ---------- 4. comparaison avec les originaux ----------
  const refTokens: number[] = []

  function appleAlbum(): Promise<RefAlbum | null> {
    const total = parts.reduce((a, p) => a + p.side.tracks.length, 0)
    refAlbumPromise ??= findAppleAlbum(album.artist, album.album, total).then((r) => (refAlbum = r))
    return refAlbumPromise
  }

  async function runReference(i: number) {
    const p = parts[i]
    if (!p?.view) return
    const token = (refTokens[i] = (refTokens[i] ?? 0) + 1)
    const pt = partsToken
    const alive = () => pt === partsToken && refTokens[i] === token
    const view = p.view
    p.ref = { status: 'searching', done: 0, total: p.side.tracks.length }
    try {
      const apple = await appleAlbum()
      if (!alive()) return
      if (!apple) {
        parts[i].ref = { status: 'none', done: 0, total: 0 }
        return
      }
      const target = $state.snapshot(parts[i].side) as Side
      const refs = matchTracks(target.tracks, apple.tracks)
      // durées d'Apple, à la milliseconde : elles remplacent celles de Discogs (souvent arrondies
      // ou absentes) quand elles concordent à 4 s près (sinon le vinyle est une autre version)
      target.tracks.forEach((tr, k) => {
        const r = refs[k]
        if (!r?.durationMs) return
        const ms = r.durationMs / 1000
        if (tr.duration === null || Math.abs(ms - tr.duration) <= 4) tr.duration = ms
      })
      parts[i].ref = { status: 'searching', done: 0, total: refs.filter((r) => r?.previewUrl).length }
      const found = await anchorTracks(view.chroma, refs, (done, total) => {
        if (alive()) parts[i].ref = { status: 'searching', done, total }
      })
      if (!alive()) return
      // titres éventuellement modifiés entre-temps : on ne reprend que les durées
      parts[i].side.tracks.forEach((tr, k) => (tr.duration = target.tracks[k].duration))
      parts[i].anchors = found
      parts[i].ref = { ...parts[i].ref, status: 'done' }
      // aucune pochette trouvée jusque-là : celle d'Apple Music
      if (!album.cover && apple.artwork) {
        const bytes = await fetchImage([apple.artwork])
        if (bytes && !album.cover) setCover(bytes, 'Apple Music')
      }
      // recalcul automatique, sauf si l'utilisateur a déjà retouché des repères
      if (parts[i].userEdited) parts[i].pendingAnchors = true
      else parts[i].detected = false
    } catch {
      if (alive()) parts[i].ref = { status: 'none', done: 0, total: 0 }
    }
  }

  $effect(() => {
    parts.forEach((p, i) => {
      if (p.view && p.ref.status === 'idle' && !p.lookingDur) runReference(i)
    })
  })

  // ---------- 4. détection ----------
  function runDetection(i: number) {
    const p = parts[i]
    if (!p?.view) return
    const v = p.view
    const anchors = $state.snapshot(p.anchors) as (Anchor | null)[]
    const d = detect(
      v.env,
      p.side.tracks.map((tr) => tr.duration),
      $state.snapshot(settings) as DetectSettings,
      anchors,
      { pcm: v.pcm, sr: ANALYSIS_RATE, chroma: v.chroma, speed: turntableSpeed(anchors) },
    )
    p.userEdited = false
    p.pendingAnchors = false
    p.bounds = { start: d.start, end: d.end }
    p.cuts = d.cuts.map((c) => ({ time: c.time, confident: c.confident }))
    p.candidates = d.candidates
    p.autoPoints = [d.start, ...d.cuts.map((c) => c.time), d.end]
    // on se place sur la première coupe à vérifier (sinon la première entre deux pistes)
    const firstDoubt = d.cuts.findIndex((c) => !c.confident)
    p.selected = firstDoubt >= 0 ? firstDoubt + 1 : Math.min(1, d.cuts.length + 1)
    p.detected = true
  }

  function redetectAll() {
    parts.forEach((_, i) => runDetection(i))
  }

  $effect(() => {
    parts.forEach((p, i) => {
      if (p.view && !p.detected && !p.lookingDur) runDetection(i)
    })
  })

  // ---------- éditeur de la face affichée ----------
  const cur = $derived(parts[activePart] as Part | undefined)
  const points = $derived(cur ? [cur.bounds.start, ...cur.cuts.map((c) => c.time), cur.bounds.end] : [])
  const pointsOk = $derived(cur ? [true, ...cur.cuts.map((c) => c.confident), true] : [])
  const curAnchors = $derived(cur ? ($state.snapshot(cur.anchors) as (Anchor | null)[]) : [])
  const recognized = $derived(curAnchors.filter(Boolean).length)
  /** vitesse réelle de la platine en % (100 = parfaite), mesurée sur les extraits */
  const speedPct = $derived.by(() => {
    const sp = turntableSpeed(curAnchors)
    return sp ? 100 / sp : null
  })

  function onEdMove(i: number, time: number) {
    const p = parts[activePart]
    if (i === 0) p.bounds.start = time
    else if (i === p.cuts.length + 1) p.bounds.end = time
    else p.cuts[i - 1] = { time, confident: true }
    p.userEdited = true
    exportDone = false
  }
  function onEdValidate(i: number) {
    const p = parts[activePart]
    if (i > 0 && i <= p.cuts.length) p.cuts[i - 1] = { ...p.cuts[i - 1], confident: true }
  }

  /** Pistes d'une face : temps relatifs au début de la face */
  function segmentsOf(p: Part) {
    if (!p.detected) return []
    return p.side.tracks.map((track, k) => ({
      track,
      start: k === 0 ? p.bounds.start : p.cuts[k - 1].time,
      end: k === p.side.tracks.length - 1 ? p.bounds.end : p.cuts[k].time,
    }))
  }
  const curSegments = $derived(cur ? segmentsOf(cur) : [])

  // ---------- 5. export ----------
  const allTracks = $derived(parts.flatMap((p) => p.side.tracks))

  /** Les fichiers à écrire : pistes découpées et taguées + pochette, rangées Artiste/Album/ */
  function prepareFiles() {
    const exportParts = parts.map((p) => {
      const side = $state.snapshot(p.side) as Side
      const off = p.view?.offset ?? 0
      return {
        idx: recordings[p.rec].mp3,
        side,
        segments: segmentsOf(p).map((s, k) => ({ track: side.tracks[k], start: s.start + off, end: s.end + off })),
      }
    })
    return { exportParts, files: buildFiles(exportParts, $state.snapshot(album) as AlbumInfo, $state.snapshot(sides) as Side[]) }
  }

  async function exportZip() {
    if (!allDetected) return
    exporting = true
    saveError = ''
    try {
      const { exportParts, files } = prepareFiles()
      download(await buildZip(files), zipName(album, exportParts.map((p) => p.side)))
      exportDone = true
    } finally {
      exporting = false
    }
  }

  async function chooseFolder() {
    const f = await pickFolder()
    if (f) folder = f
    return f
  }

  async function exportToFolder() {
    if (!allDetected) return
    saveError = ''
    saveResult = null
    const target = folder ?? (await chooseFolder())
    if (!target) return
    if (!(await target.ensureAccess())) {
      saveError = t('folderDenied')
      return
    }
    exporting = true
    try {
      const { files } = prepareFiles()
      saveProgress = { done: 0, total: files.length }
      let replaced = 0
      for (const f of files) {
        if (f.path.endsWith('.mp3') && (await target.exists(f.path))) replaced++
        await target.write(f.path, f.data)
        saveProgress = { done: saveProgress.done + 1, total: files.length }
      }
      saveResult = { count: files.filter((f) => f.path.endsWith('.mp3')).length, replaced, where: albumFolder(album) }
      exportDone = true
    } catch (e) {
      saveError = `${t('folderError')} (${e instanceof Error ? e.message : String(e)})`
    } finally {
      exporting = false
      saveProgress = null
    }
  }

  /** Aperçu des noms : 01 - Titre.mp3… */
  const previewNames = $derived(
    trackFileNames(
      album,
      sides,
      parts.flatMap((p) => p.side.tracks.map((track) => ({ side: p.side, track }))),
    ),
  )

  async function onCoverDrop(e: DragEvent) {
    e.preventDefault()
    const f = e.dataTransfer?.files?.[0]
    if (f) await coverFromFile(f)
  }

  /** Pochettes proposées : fiche Discogs (toutes ses images), Cover Art Archive, Apple Music */
  const coverChoices = $derived(coverOptions(release, refAlbum?.artwork))

  async function coverFromFile(f: File) {
    coverError = ''
    if (!f.type.startsWith('image/')) {
      coverError = t('coverBadFile')
      return
    }
    coverBusy = 'file'
    try {
      setCover(await normalizeImage(await f.arrayBuffer()), f.name)
      coverPicker = false
    } catch {
      coverError = t('coverBadFile')
    } finally {
      coverBusy = ''
    }
  }

  async function pickCover(o: CoverOption) {
    coverError = ''
    coverBusy = o.key
    try {
      const bytes = await fetchImage(o.urls)
      if (!bytes) throw new Error('image')
      setCover(await normalizeImage(bytes), o.source)
      coverPicker = false
    } catch {
      coverError = t('coverFetchFail')
    } finally {
      coverBusy = ''
    }
  }

  /** Autre face / autre disque du même album : on garde l'album, on recharge des fichiers */
  function another() {
    recordings.forEach(dispose)
    recordings = []
    resetParts()
    step = 1
  }

  function newAlbum() {
    another()
    release = null
    sides = []
    results = []
    searched = false
    query = ''
    urlInput = ''
    refAlbum = null
    refAlbumPromise = null
  }

  // ---------- utilitaires ----------
  function fmt(s: number | null | undefined, decimals = 1) {
    if (s === null || s === undefined || !isFinite(s)) return '—'
    // arrondi d'abord, sinon 59,97 s s'affiche « 0:60.0 »
    const f = 10 ** decimals
    const total = Math.round(s * f) / f
    const m = Math.floor(total / 60)
    const r = total - m * 60
    return `${m}:${r.toFixed(decimals).padStart(decimals ? 3 + decimals : 2, '0')}`
  }
  const sideLength = (s: Side) => s.tracks.reduce((a, tr) => a + (tr.duration ?? 0), 0)
  const known = (s: Side) => s.tracks.every((tr) => tr.duration !== null)

  /** Face (ou disque) dont la durée colle à ton enregistrement, seulement si elle se démarque nettement */
  function best<T>(items: T[], diff: (x: T) => number | null, total: number): T | null {
    const scored = items.map((x) => ({ x, d: diff(x) })).filter((s) => s.d !== null) as { x: T; d: number }[]
    scored.sort((a, b) => a.d - b.d)
    if (!scored.length || scored[0].d > Math.max(25, total * 0.08)) return null
    if (scored[1] && scored[1].d - scored[0].d < 8) return null
    return scored[0].x
  }
  const bestSide = $derived.by(() => {
    const r = recordings[0]
    if (!r || mode !== 'side') return null
    return best(sides, (s) => (known(s) ? Math.abs(sideLength(s) - r.mp3.duration) : null), r.mp3.duration)?.letter ?? null
  })
  const bestDisc = $derived.by(() => {
    if (mode === 'side' || !filesOk) return null
    const total = recordings.reduce((a, r) => a + r.mp3.duration, 0)
    return best(
      discs,
      (d) => {
        const ss = sidesOfDisc(d)
        if (ss.length < 2 || !ss.every(known)) return null
        if (mode === 'disc1') return Math.abs(ss.reduce((a, s) => a + sideLength(s), 0) - total)
        return Math.abs(sideLength(ss[0]) - recordings[0].mp3.duration) + Math.abs(sideLength(ss[1]) - recordings[1].mp3.duration)
      },
      total,
    )
  })
  const partLabel = (p: Part) => `${t('side')} ${p.side.letter}`
</script>

<div class="shell">
  <header class="top">
    <div class="brand">
      <svg viewBox="0 0 32 32" width="30" height="30" aria-hidden="true">
        <circle cx="16" cy="16" r="15" fill="var(--fg)" />
        <circle cx="16" cy="16" r="11.5" fill="none" stroke="var(--bg)" stroke-opacity=".18" />
        <circle cx="16" cy="16" r="8.5" fill="none" stroke="var(--bg)" stroke-opacity=".18" />
        <circle cx="16" cy="16" r="5" fill="var(--accent)" />
        <circle cx="16" cy="16" r="1.1" fill="var(--bg)" />
      </svg>
      <div>
        <h1>Sillon</h1>
        <p class="muted">{t(tool === 'cut' ? 'tagline' : 'taglineTags')}</p>
      </div>
    </div>
    <div class="lang" role="group" aria-label="Language">
      <button class:on={i18n.lang === 'fr'} onclick={() => setLang('fr')}>FR</button>
      <button class:on={i18n.lang === 'en'} onclick={() => setLang('en')}>EN</button>
    </div>
  </header>

  <nav class="tools">
    <button class:on={tool === 'cut'} aria-current={tool === 'cut' ? 'page' : undefined} onclick={() => showTool('cut')}>
      ✂ {t('toolCut')}
    </button>
    <button class:on={tool === 'tags'} aria-current={tool === 'tags' ? 'page' : undefined} onclick={() => showTool('tags')}>
      🏷 {t('toolTags')}
    </button>
  </nav>

  {#if tagsModule}
    <div hidden={tool !== 'tags'}>
      {#await tagsModule}
        <p class="muted"><span class="spinner"></span> {t('loading')}</p>
      {:then module}
        <module.default />
      {:catch e}
        <p class="error">{String(e)}</p>
      {/await}
    </div>
  {/if}

  {#if tool === 'cut'}
  <!-- Barre d'étapes -->
  <nav class="stepper">
    {#each steps as key, i}
      {@const n = i + 1}
      <button
        class="st"
        class:current={step === n}
        class:done={n < reachable || (n === 5 && exportDone)}
        disabled={n > reachable}
        aria-current={step === n ? 'step' : undefined}
        onclick={() => go(n)}
      >
        <span class="dot">{step !== n && (n < reachable || (n === 5 && exportDone)) ? '✓' : n}</span>
        <span class="lbl">{n === 3 && mode !== 'side' ? t('sDisc') : t(key)}</span>
      </button>
      {#if n < 5}<span class="bar" class:filled={n < reachable}></span>{/if}
    {/each}
  </nav>

  <!-- Rappel du contexte -->
  {#if step > 1 && (recordings.length || release)}
    <div class="context">
      {#each recordings as r}<button class="chip" onclick={() => go(1)}>♪ {r.name}</button>{/each}
      {#if release && step > 2}<button class="chip" onclick={() => go(2)}>◉ {album.artist} — {album.album}</button>{/if}
      {#if parts.length && step > 3}
        <button class="chip" onclick={() => go(3)}
          >{t('disc')} {parts[0].side.disc} · {parts.length > 1 ? t('sidesWord') : t('side')} {parts.map((p) => p.side.letter).join(' + ')}</button
        >
      {/if}
    </div>
  {/if}

  <main>
    <!-- 1. FICHIERS -->
    {#if step === 1}
      <section class="panel">
        <h2>{t('fileTitle')}</h2>
        <p class="lead">{t('fileSub')}</p>

        <div class="modes" role="radiogroup" aria-label={t('modeAria')}>
          <button class="mode" class:on={mode === 'side'} role="radio" aria-checked={mode === 'side'} onclick={() => setMode('side')}>
            <span class="mode-ico">◐</span>
            <strong>{t('modeSide')}</strong>
            <span class="muted small">{t('modeSideSub')}</span>
          </button>
          <button class="mode" class:on={mode !== 'side'} role="radio" aria-checked={mode !== 'side'} onclick={() => setMode('disc1')}>
            <span class="mode-ico">●</span>
            <strong>{t('modeDisc')}</strong>
            <span class="muted small">{t('modeDiscSub')}</span>
          </button>
        </div>
        {#if mode !== 'side'}
          <div class="submodes" role="radiogroup" aria-label={t('modeDisc')}>
            <label class="sub" class:on={mode === 'disc1'}>
              <input type="radio" name="discmode" checked={mode === 'disc1'} onchange={() => setMode('disc1')} />
              <span><strong>{t('disc1')}</strong> <span class="muted small">— {t('disc1Sub')}</span></span>
            </label>
            <label class="sub" class:on={mode === 'disc2'}>
              <input type="radio" name="discmode" checked={mode === 'disc2'} onchange={() => setMode('disc2')} />
              <span><strong>{t('disc2')}</strong> <span class="muted small">— {t('disc2Sub')}</span></span>
            </label>
          </div>
        {/if}

        {#if recordings.length}
          <ul class="filelist">
            {#each recordings as r, i (r.url)}
              <li>
                <span class="fnum">{mode === 'disc2' ? `${t('sideShort')} ${i + 1}` : '♪'}</span>
                <span class="fname">
                  <strong>{r.name}</strong>
                  <span class="muted mono small">
                    {fmt(r.mp3.duration, 0)} · {r.mp3.first.sampleRate / 1000} kHz · {r.mp3.vbr ? 'VBR' : `${r.mp3.first.bitrate / 1000} kbps`}
                    {#if r.error}· <span class="error">{t('notMp3')}</span>{:else if !r.ready}· <span class="spinner"></span>{:else}· ✓{/if}
                  </span>
                </span>
                <button class="ghost sm" onclick={() => removeFile(i)} aria-label={t('removeFile')}>✕</button>
              </li>
            {/each}
          </ul>
          {#if mode === 'disc2' && recordings.length === 2}
            <button class="ghost sm" onclick={swapFiles}>⇅ {t('swapFiles')}</button>
          {/if}
        {/if}

        {#if !filesOk}
          <label
            class="drop"
            class:compact={recordings.length > 0}
            class:over={dragOver}
            ondragover={(e) => {
              e.preventDefault()
              dragOver = true
            }}
            ondragleave={() => (dragOver = false)}
            ondrop={onDrop}
          >
            <input
              type="file"
              accept="audio/mpeg,.mp3"
              multiple={mode === 'disc2'}
              onchange={(e) => {
                const input = e.currentTarget as HTMLInputElement
                addFiles([...(input.files ?? [])])
                input.value = ''
              }}
            />
            <svg class="disc" viewBox="0 0 64 64" aria-hidden="true">
              <circle cx="32" cy="32" r="30" fill="currentColor" opacity=".08" />
              <circle cx="32" cy="32" r="22" fill="none" stroke="currentColor" opacity=".2" />
              <circle cx="32" cy="32" r="15" fill="none" stroke="currentColor" opacity=".2" />
              <circle cx="32" cy="32" r="8" fill="var(--accent)" />
              <circle cx="32" cy="32" r="1.6" fill="var(--panel)" />
            </svg>
            <strong class="big">
              {mode === 'disc2' ? (recordings.length ? t('dropSecond') : t('dropTwo')) : mode === 'disc1' ? t('dropDisc') : t('dropHint')}
            </strong>
            <span class="muted small">{t('dropOr')}</span>
            <span class="pill">{mode === 'disc2' && !recordings.length ? t('browseMany') : t('browse')}</span>
          </label>
        {/if}
        {#if fileError}<p class="error">{fileError}</p>{/if}
      </section>
    {/if}

    <!-- 2. ALBUM -->
    {#if step === 2}
      <section class="panel">
        <h2>{t('albumTitle')}</h2>
        <p class="lead">{t('albumSub')}</p>
        {#if !pasteMode}
          <form
            class="searchbar"
            onsubmit={(e) => {
              e.preventDefault()
              doSearch()
            }}
          >
            <input type="search" bind:value={query} placeholder={t('searchPlaceholder')} />
            <button class="primary" disabled={busy === 'search'}>{busy === 'search' ? '…' : t('search')}</button>
          </form>
        {:else}
          <form
            class="searchbar"
            onsubmit={(e) => {
              e.preventDefault()
              openUrl()
            }}
          >
            <input type="url" bind:value={urlInput} placeholder={t('urlPlaceholder')} aria-label="Discogs URL" />
            <button class="primary" disabled={busy === 'release'}>{busy === 'release' ? '…' : t('open')}</button>
          </form>
        {/if}
        <button class="linkbtn" onclick={() => ((pasteMode = !pasteMode), (discogsError = ''))}>
          {pasteMode ? t('searchToggle') : t('pasteToggle')}
        </button>
        {#if !hasToken() && !pasteMode}<p class="muted small">{t('viaMb')}</p>{/if}
        {#if discogsError}<p class="error">{discogsError}</p>{/if}
        {#if !pasteMode && searched && !results.length}<p class="muted">{t('noResults')}</p>{/if}
        {#if !pasteMode && results.length}
          <ul class="results">
            {#each results as r (r.key)}
              <li>
                <button class:loading={busy === `r${r.key}`} disabled={busy.startsWith('r')} onclick={() => pickResult(r)}>
                  <span class="ph">
                    {#if r.thumb}<img
                        src={r.thumb}
                        alt=""
                        loading="lazy"
                        onerror={(e) => ((e.currentTarget as HTMLImageElement).style.display = 'none')}
                      />{/if}
                  </span>
                  <span class="r-text">
                    <strong>{r.title}</strong>
                    <span class="muted small">{r.sub}</span>
                    {#if r.sub2}<span class="muted small">{r.sub2}</span>{/if}
                  </span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/if}

    <!-- 3. FACE OU DISQUE -->
    {#if step === 3 && release}
      <section class="panel">
        <div class="release-head">
          {#if coverUrl}<img src={coverUrl} alt="" />{:else if release.images?.[0]}<img src={release.images[0].uri150} alt="" />{/if}
          <div>
            <h2>{mode === 'side' ? t('sideTitle') : t('discTitle')}</h2>
            <p class="lead">
              {album.artist} — {album.album}{release.year ? ` (${release.year})` : ''}
              {#if release.uri}<a class="src" href={release.uri} target="_blank" rel="noreferrer"
                  >{release.source === 'musicbrainz' ? 'MusicBrainz' : 'Discogs'} ↗</a
                >{/if}
            </p>
          </div>
        </div>
        {#if !sides.length}
          <p class="error">{t('noSides')}</p>
        {:else}
          {#if release.source === 'musicbrainz'}<p class="note">{t('mbFallback')}</p>{/if}
          {#if sides[0].estimated}<p class="note">{t('estimated')}</p>{/if}

          {#snippet sideCard(s: Side, i: number, clickable: boolean, match: boolean)}
            <div class="side-card" class:match>
              {#if clickable}
                <button class="side-main" onclick={() => setupParts([s])}>
                  <span class="label-disc"><span>{s.letter}</span></span>
                  <span class="side-info">
                    <strong>{t('disc')} {s.disc} · {t('side')} {s.letter}</strong>
                    <span class="muted small"
                      >{s.tracks.length} {t('tracks')} · {#if known(s)}{fmt(sideLength(s), 0)}{:else}{t('durMissing')}{/if}</span
                    >
                    {#if match}<span class="match-tag">≈ {t('yourFile')}</span>{/if}
                  </span>
                </button>
              {:else}
                <div class="side-main static">
                  <span class="label-disc"><span>{s.letter}</span></span>
                  <span class="side-info">
                    <strong>{t('side')} {s.letter}</strong>
                    <span class="muted small"
                      >{s.tracks.length} {t('tracks')} · {#if known(s)}{fmt(sideLength(s), 0)}{:else}{t('durMissing')}{/if}</span
                    >
                  </span>
                </div>
              {/if}
              <ol class="mini">
                {#each s.tracks as tr}<li><span class="mono">{tr.position}</span> {tr.title}</li>{/each}
              </ol>
              {#if s.estimated}
                <div class="shift">
                  <button class="ghost sm" disabled={i === 0} title={t('moveLeft')} onclick={() => shift(i - 1, 1)}>← {s.tracks[0].position}</button>
                  <button class="ghost sm" disabled={i === sides.length - 1} title={t('moveRight')} onclick={() => shift(i, -1)}
                    >{s.tracks[s.tracks.length - 1].position} →</button
                  >
                </div>
              {/if}
            </div>
          {/snippet}

          {#if mode === 'side'}
            <div class="sides">
              {#each sides as s, i (s.letter)}
                {@render sideCard(s, i, true, s.letter === bestSide)}
              {/each}
            </div>
          {:else}
            <div class="discs">
              {#each discs as d (d)}
                {@const ss = sidesOfDisc(d)}
                <div class="disc-card" class:match={bestDisc === d}>
                  <div class="disc-head">
                    <div>
                      <strong>{t('disc')} {d}</strong>
                      <span class="muted small">
                        · {t('sidesWord')} {ss.map((s) => s.letter).join(' + ')}
                        {#if ss.every(known)}· {fmt(ss.reduce((a, s) => a + sideLength(s), 0), 0)}{/if}
                      </span>
                      {#if bestDisc === d}<span class="match-tag">≈ {mode === 'disc1' ? t('yourFile') : t('yourFiles')}</span>{/if}
                    </div>
                    <button class="primary" disabled={mode === 'disc2' && ss.length < 2} onclick={() => setupParts(ss)}>{t('chooseDisc')}</button>
                  </div>
                  <div class="disc-sides">
                    {#each ss as s (s.letter)}
                      {@render sideCard(s, sides.indexOf(s), false, false)}
                    {/each}
                  </div>
                  {#if mode === 'disc2' && ss.length >= 2}
                    <p class="muted small files-map">
                      {#each ss.slice(0, 2) as s, k}{k ? ' · ' : ''}{t('side')} {s.letter} ← {recordings[k]?.name}{/each}
                    </p>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        {/if}
      </section>
    {/if}

    <!-- 4. COUPES -->
    {#if step === 4 && parts.length}
      <section class="panel">
        <div class="head-row">
          <div>
            <h2>{t('cutsTitle')}</h2>
            <p class="lead">{t('cutsSub')}</p>
          </div>
          {#if allDetected}
            <span class="status" class:warn={doubtfulCount > 0}>
              {doubtfulCount > 0 ? `⚠ ${doubtfulCount} ${t('cutsDoubt')}` : '✓ ' + t('cutsOk')}
            </span>
          {/if}
        </div>

        {#if mode === 'disc1' && parts.length > 1}
          <div class="splitline">
            {#if splitAt === null}
              <span class="spinner"></span> {t('splitSearching')}
            {:else}
              <span>💿 {t('splitFound')} <strong class="mono">{fmt(splitAt, 0)}</strong></span>
              <button class="ghost sm" onclick={() => applySplit(splitAt! - 10)}>−10 s</button>
              <button class="ghost sm" onclick={() => applySplit(splitAt! + 10)}>+10 s</button>
              <form
                class="split-form"
                onsubmit={(e) => {
                  e.preventDefault()
                  applySplitInput()
                }}
              >
                <input class="mono" bind:value={splitInput} aria-label={t('splitFound')} />
                <button class="ghost sm">{t('splitApply')}</button>
              </form>
            {/if}
          </div>
        {/if}

        {#if parts.length > 1}
          <div class="tabs" role="tablist">
            {#each parts as p, i}
              {@const dc = p.cuts.filter((c) => !c.confident).length}
              <button class="tab" class:on={activePart === i} role="tab" aria-selected={activePart === i} onclick={() => (activePart = i)}>
                <span class="label-disc sm"><span>{p.side.letter}</span></span>
                {partLabel(p)}
                {#if !p.detected}<span class="spinner"></span>{:else if dc}<span class="tab-warn">⚠ {dc}</span>{:else}<span class="tab-ok">✓</span>{/if}
              </button>
            {/each}
          </div>
        {/if}

        {#if cur}
          {#if cur.durationsNote}<p class="note">{cur.durationsNote}</p>{/if}
          <div class="refline" class:ok={cur.ref.status === 'done' && recognized > 0}>
            {#if cur.ref.status === 'idle' || cur.ref.status === 'searching'}
              <span class="spinner"></span>
              {t('refSearching')}{#if cur.ref.total} — {cur.ref.done}/{cur.ref.total}{/if}
            {:else if cur.ref.status === 'done'}
              ♫ {recognized}/{cur.side.tracks.length} {t('refDone')}
              {#if speedPct !== null}<span class="speed" title={t('speedHelp')}>· {t('speed')} {speedPct.toFixed(1).replace('.', ',')} %</span>{/if}
              {#if refAlbum}<a href={refAlbum.url} target="_blank" rel="noreferrer">{refAlbum.name} ↗</a>{/if}
              {#if cur.pendingAnchors}<button class="ghost sm" onclick={() => runDetection(activePart)}>{t('refApply')}</button>{/if}
            {:else}
              {t('refNone')}
            {/if}
          </div>
          {#if recordings[cur.rec]?.error}
            <p class="error">{t('notMp3')}</p>
          {:else if !cur.view}
            <p class="muted"><span class="spinner"></span> {t('decoding')}</p>
          {:else if !cur.detected}
            <p class="muted"><span class="spinner"></span> {t('analysing')}</p>
          {/if}
          {#if cur.detected && cur.view}
            {#key `${partsToken}-${activePart}-${cur.view.offset}`}
              <CutEditor
                pcm={cur.view.pcm}
                sr={ANALYSIS_RATE}
                duration={cur.view.duration}
                {points}
                confident={pointsOk}
                auto={cur.autoPoints}
                labels={cur.side.tracks.map((tr) => tr.position)}
                anchors={curAnchors}
                candidates={cur.candidates}
                player={cur.view.player}
                bind:selected={parts[activePart].selected}
                onmove={onEdMove}
                onvalidate={onEdValidate}
              />
            {/key}
            <ul class="tracks">
              {#each curSegments as seg, i (seg.track.position)}
                {@const cut = i > 0 ? cur.cuts[i - 1] : null}
                {@const diff = seg.track.duration ? seg.end - seg.start - seg.track.duration : 0}
                <li class:doubt={cut && !cut.confident} class:sel={cur.selected === i || cur.selected === i + 1}>
                  <button class="pos mono" title={t('edGoTo')} onclick={() => (parts[activePart].selected = i)}
                    >{seg.track.position}{#if curAnchors[i]}<span class="heard" title="{t('refHeard')} {fmt(curAnchors[i]!.time, 0)}">♫</span>{/if}</button
                  >
                  <input class="title" bind:value={parts[activePart].side.tracks[i].title} aria-label={t('title')} />
                  <button class="time mono" title={t('edGoTo')} onclick={() => (parts[activePart].selected = i)}>{fmt(seg.start)}</button>
                  <span class="dur mono">
                    {fmt(seg.end - seg.start, 0)}
                    {#if seg.track.duration}<small class:warn={Math.abs(diff) > 8}>/ {fmt(seg.track.duration, 0)}</small>{/if}
                  </span>
                  <span class="acts">
                    {#if cut && !cut.confident}<span class="badge">{t('doubtful')}</span>{/if}
                    <button class="ghost sm" title={t('listenTrack')} onclick={() => cur.view?.player.playRange(seg.start, seg.end)}>▶</button>
                  </span>
                </li>
              {/each}
            </ul>
            {#if parts.length > 1 && activePart < parts.length - 1}
              <button class="ghost next-side" onclick={() => (activePart = activePart + 1)}>
                {t('nextSideTab')} {parts[activePart + 1].side.letter} →
              </button>
            {/if}
          {/if}
          <details class="advanced">
            <summary>{t('advanced')}</summary>
            <div class="grid">
              <label>{t('leadMargin')}<input type="number" step="0.1" min="0" bind:value={settings.leadMargin} /></label>
              <label>{t('tailMargin')}<input type="number" step="0.1" min="0" bind:value={settings.tailMargin} /></label>
              <label>{t('preRoll')}<input type="number" step="0.1" min="0" bind:value={settings.preRoll} /></label>
              <label>{t('searchWindow')}<input type="number" step="1" min="2" bind:value={settings.searchWindow} /></label>
              <label
                >{t('sensitivity')} <span class="mono">{settings.sensitivity.toFixed(2)}</span>
                <input type="range" min="0.1" max="0.8" step="0.05" bind:value={settings.sensitivity} />
              </label>
            </div>
            <button class="ghost" onclick={redetectAll}>{t('redetect')}</button>
          </details>
        {/if}
      </section>
    {/if}

    <!-- 5. EXPORT -->
    {#if step === 5 && allDetected}
      <section class="panel">
        <h2>{t('exportTitle')}</h2>
        <p class="lead">{t('exportSub')}</p>
        <div class="export">
          <div class="cover-col">
            <div class="cover" role="figure" ondragover={(e) => e.preventDefault()} ondrop={onCoverDrop} title={t('coverDrop')}>
              {#if coverUrl}<img src={coverUrl} alt={t('cover')} />{:else}<span class="muted small">{t('noCover')}</span>{/if}
            </div>
            {#if coverSource}<span class="muted small cover-src">{coverSource}</span>{/if}
            <button class="ghost sm" onclick={() => ((coverPicker = !coverPicker), (coverError = ''))}>
              🖼 {t('coverChange')}
            </button>
          </div>
          <div class="meta">
            <label>{t('artist')}<input bind:value={album.artist} /></label>
            <label>{t('album')}<input bind:value={album.album} /></label>
            <div class="row2">
              <label>{t('year')}<input type="number" bind:value={album.year} /></label>
              <label>{t('genre')}<input bind:value={album.genre} /></label>
            </div>
          </div>
        </div>
        {#if coverPicker}
          <div class="cover-picker">
            <p class="small"><strong>{t('coverChoose')}</strong></p>
            <div class="cover-grid">
              {#each coverChoices as o (o.key)}
                <button class="cover-opt" class:loading={coverBusy === o.key} disabled={!!coverBusy} onclick={() => pickCover(o)}>
                  <img src={o.thumb} alt="" loading="lazy" onerror={(e) => ((e.currentTarget as HTMLImageElement).style.visibility = 'hidden')} />
                  <span>{o.source}</span>
                </button>
              {/each}
              <button class="cover-opt file" disabled={!!coverBusy} onclick={() => coverInput?.click()}>
                <span class="plus">📁</span>
                <span>{t('coverFromPc')}</span>
              </button>
            </div>
            <input
              bind:this={coverInput}
              type="file"
              accept="image/*"
              hidden
              onchange={(e) => {
                const f = (e.currentTarget as HTMLInputElement).files?.[0]
                if (f) coverFromFile(f)
                ;(e.currentTarget as HTMLInputElement).value = ''
              }}
            />
            <div class="picker-foot">
              {#if coverUrl}<button class="linkbtn" onclick={() => ((coverPicker = false), setCover(null))}>{t('coverRemove')}</button>{/if}
              <span class="muted small">{t('coverDrop')}</span>
            </div>
            {#if coverBusy}<p class="muted small"><span class="spinner"></span> {t('loading')}</p>{/if}
            {#if coverError}<p class="error small">{coverError}</p>{/if}
          </div>
        {/if}
        <p class="muted small files-title">{allTracks.length} {t('files')}</p>
        <div class="tree mono small">
          <div class="tree-dir">📁 {albumFolder(album)}/</div>
          <ul>
            {#each previewNames as name, i (`${i}-${name}`)}<li>{name}</li>{/each}
            {#if coverUrl}<li class="muted">cover.jpg</li>{/if}
          </ul>
        </div>

        {#if canFolder}
          <div class="folder-box">
            <div class="folder-line">
              <span class="muted small">{t('folderLabel')}</span>
              <strong class="mono folder-path" title={folder?.label}>{folder ? folder.label : t('folderNone')}</strong>
              <button class="ghost sm" onclick={chooseFolder} disabled={exporting}>{folder ? t('folderChange') : t('folderChoose')}</button>
            </div>
            <p class="muted small">{t('folderHelp')}</p>
          </div>
        {/if}

        <div class="cta">
          {#if canFolder}
            <button class="primary big" disabled={exporting} onclick={exportToFolder}>
              {#if saveProgress}{t('saving')} {saveProgress.done}/{saveProgress.total}{:else}💾 {t('saveToFolder')}{/if}
            </button>
            <button class="ghost" disabled={exporting} onclick={exportZip}>⤓ {t('exportZip')}</button>
          {:else}
            <button class="primary big" disabled={exporting} onclick={exportZip}>
              {exporting ? t('exporting') : '⤓ ' + t('exportBtn')}
            </button>
          {/if}
        </div>
        {#if saveResult}
          <div class="saved">
            <span class="ok">✓ {saveResult.count} {t('savedIn')}</span>
            <span class="mono small">{folder?.label}/{saveResult.where}</span>
            {#if saveResult.replaced}<span class="muted small">({saveResult.replaced} {t('replaced')})</span>{/if}
            {#if folder?.open}<button class="ghost sm" onclick={() => folder?.open?.(saveResult!.where)}>📂 {t('openFolder')}</button>{/if}
          </div>
        {:else if exportDone}
          <p class="ok">✓ {t('done')}</p>
        {/if}
        {#if saveError}<p class="error">{saveError}</p>{/if}
        {#if exportDone}
          <div class="after">
            <button class="ghost" onclick={another}>↻ {mode === 'side' ? t('nextSide') : t('nextDisc')}</button>
            <button class="linkbtn" onclick={newAlbum}>{t('newAlbum')}</button>
          </div>
        {/if}
      </section>
    {/if}
  </main>

  <!-- Navigation bas de page -->
  <footer class="nav">
    <button class="ghost" disabled={step === 1} onclick={() => go(step - 1)}>← {t('back')}</button>
    {#if step < 5}
      <button class="primary" disabled={step + 1 > reachable} onclick={() => go(step + 1)}>{t('next')} →</button>
    {/if}
  </footer>
  {/if}
</div>
