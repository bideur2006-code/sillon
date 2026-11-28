<script lang="ts">
  // Mode Tags : choisir des fichiers ou un dossier → retrouver l'album → vérifier → écrire.
  import './tags/wasm'
  import { readAudio, writeAudio, type AudioInfo } from './tags/engine'
  import { emptyValues, type TagValues } from './tags/values'
  import { albumFields, albumTracks, type AlbumFields, type AlbumTrack } from './tags/album'
  import { matchFiles, numberFromName, titlesFromName, normalize } from './tags/match'
  import { audioAccessSupported, groupByFolder, pickAudio, type AudioItem, type Group } from './tags/access'
  import {
    search as discogsSearch,
    getRelease,
    releaseFromMaster,
    parseDiscogsUrl,
    fetchCover,
    hasToken,
    DiscogsError,
    type Release,
  } from './discogs'
  import { searchVinyl, releaseFromMb, parseMbUrl } from './musicbrainz'
  import { findAppleAlbum } from './reference'
  import { coverOptions, fetchImage, normalizeImage, type CoverOption } from './cover'
  import { t, type Key } from './i18n.svelte'

  interface Loaded {
    info?: AudioInfo
    error?: string
  }
  interface TagGroup extends Group {
    /** nom d'album commun, quand un même dossier en contient plusieurs */
    sub?: string
    done?: boolean
  }
  type RowFields = Pick<TagValues, 'title' | 'artist' | 'track' | 'trackTotal' | 'disc' | 'isrc'>
  interface Row {
    item: AudioItem
    info: AudioInfo | null
    error: string
    include: boolean
    /** indice dans la liste des pistes de l'album, -1 = aucune */
    match: number
    sure: boolean
    values: RowFields
    status: '' | 'ok' | 'error'
    message: string
  }
  interface Hit {
    key: string
    title: string
    sub: string
    sub2?: string
    thumb?: string
    count: number
    discogsId?: number
    mbid?: string
  }

  const supported = audioAccessSupported()
  let stage = $state<'pick' | 'groups' | 'album' | 'review'>('pick')
  let groups = $state.raw<TagGroup[]>([])
  let current = $state(0)
  const cache = new Map<string, Loaded>()
  let loading = $state<{ done: number; total: number } | null>(null)
  let pickError = $state('')
  let rows = $state<Row[]>([])

  let query = $state('')
  let urlInput = $state('')
  let pasteMode = $state(false)
  let results = $state<Hit[]>([])
  let searched = $state(false)
  let busy = $state('')
  let searchError = $state('')

  let release = $state.raw<Release | null>(null)
  let tracks = $state.raw<AlbumTrack[]>([])
  const emptyFields = (): AlbumFields => ({
    albumArtist: '',
    album: '',
    date: '',
    genre: '',
    label: '',
    catalogNumber: '',
    barcode: '',
    discTotal: '',
    compilation: '',
    mbReleaseId: '',
  })
  let fields = $state<AlbumFields>(emptyFields())

  // pochette : null = on garde celle des fichiers
  let cover = $state.raw<ArrayBuffer | null>(null)
  let coverUrl = $state('')
  let coverSource = $state('')
  let coverPicker = $state(false)
  let coverBusy = $state('')
  let coverError = $state('')
  let coverInput: HTMLInputElement | undefined = $state()
  let appleArtwork = $state('')
  let coverFile = $state(true)

  let confirming = $state(false)
  let writing = $state<{ done: number; total: number } | null>(null)
  let summary = $state<{ ok: number; failed: number; noEmbed: number; covers: number } | null>(null)

  const group = $derived(groups[current])
  const selected = $derived(rows.filter((r) => r.include && r.info))
  const doubtful = $derived(rows.filter((r) => r.include && r.match >= 0 && !r.sure).length)
  const duplicates = $derived.by(() => {
    const seen = new Set<number>()
    const twice = new Set<number>()
    for (const r of rows) {
      if (!r.include || r.match < 0) continue
      if (seen.has(r.match)) twice.add(r.match)
      seen.add(r.match)
    }
    return twice
  })
  const missing = $derived(release ? tracks.filter((_, i) => !rows.some((r) => r.include && r.match === i)) : [])
  const coverChoices = $derived(coverOptions(release, appleArtwork || null))

  const groupName = (g: TagGroup) => `${g.dir || t('tgFiles')}${g.sub !== undefined ? ` · ${g.sub || t('tgNoAlbum')}` : ''}`
  const message = (e: unknown) => (e instanceof Error ? e.message : String(e))

  // ---------- 1. choix des fichiers ----------
  async function pick(kind: 'files' | 'folder') {
    pickError = ''
    try {
      const items = await pickAudio(kind)
      if (!items) return
      if (!items.length) {
        pickError = t('tgNothing')
        return
      }
      cache.clear()
      groups = groupByFolder(items)
      if (groups.length === 1) await openGroup(0)
      else stage = 'groups'
    } catch (e) {
      pickError = message(e)
    }
  }

  async function load(items: AudioItem[]) {
    loading = { done: 0, total: items.length }
    for (const item of items) {
      if (!cache.has(item.id)) {
        try {
          if (!item.size) throw new Error(t('tgEmptyFile'))
          cache.set(item.id, { info: await readAudio(await item.read()) })
        } catch (e) {
          cache.set(item.id, { error: item.size ? t('tgUnreadable') : message(e) })
        }
      }
      loading = { done: loading.done + 1, total: items.length }
    }
    loading = null
  }

  async function openGroup(i: number) {
    if (loading) return
    const g = groups[i]
    await load(g.items)

    // un dossier « fourre-tout » avec plusieurs albums : on les traite un par un
    if (g.sub === undefined) {
      const byAlbum = new Map<string, { name: string; items: AudioItem[] }>()
      for (const item of g.items) {
        const name = cache.get(item.id)?.info?.values.album ?? ''
        const key = normalize(name)
        const entry = byAlbum.get(key) ?? { name, items: [] }
        entry.items.push(item)
        byAlbum.set(key, entry)
      }
      if ([...byAlbum.keys()].filter(Boolean).length > 1) {
        const split = [...byAlbum.values()].map((a) => ({ dir: g.dir, sub: a.name, items: a.items }))
        groups = [...groups.slice(0, i), ...split, ...groups.slice(i + 1)]
        stage = 'groups'
        return
      }
    }

    current = i
    rows = g.items.map((item) => {
      const c = cache.get(item.id)!
      return {
        item,
        info: c.info ?? null,
        error: c.error ?? '',
        include: false,
        match: -1,
        sure: false,
        values: currentFields(item, c.info),
        status: '',
        message: '',
      }
    })
    results = []
    searched = false
    searchError = ''
    urlInput = ''
    appleArtwork = ''
    summary = null
    confirming = false
    release = null
    setCover(null)
    query = guessQuery()
    stage = 'album'
  }

  /** Valeurs d'un fichier d'après ses tags, complétées par son nom. */
  function currentFields(item: AudioItem, info?: AudioInfo): RowFields {
    const v = info?.values ?? emptyValues()
    const n = numberFromName(item.name)
    return {
      title: v.title || titlesFromName(item.name).at(-1)!.trim(),
      artist: v.artist,
      track: v.track || (n.track ? String(n.track) : ''),
      trackTotal: '',
      disc: v.disc || (n.disc ? String(n.disc) : ''),
      isrc: '',
    }
  }

  function mostCommon(values: string[]): string {
    const count = new Map<string, number>()
    for (const v of values) if (v) count.set(v, (count.get(v) ?? 0) + 1)
    return [...count].sort((a, b) => b[1] - a[1])[0]?.[0] ?? ''
  }

  /** Recherche proposée : artiste et album des tags, sinon les noms de dossiers (ou de fichier). */
  function guessQuery(): string {
    const values = rows.flatMap((r) => (r.info ? [r.info.values] : []))
    const artist = mostCommon(values.map((v) => v.albumArtist || v.artist))
    const albumName = mostCommon(values.map((v) => v.album))
    const folders = (group?.dir ?? '').split('/').slice(-2).join(' ')
    const text = albumName ? `${artist} ${albumName}` : rows.length > 1 && folders ? folders : `${artist} ${rows[0]?.values.title ?? ''}`
    return text
      .replace(/[([{][^)\]}]*[)\]}]/g, ' ')
      .replace(/\b(various artists|musique|music)\b/gi, ' ')
      .replace(/[_.-]+/g, ' ')
      .replace(/\s+/g, ' ')
      .trim()
  }

  // ---------- 2. album ----------
  function showError(e: unknown) {
    const map: Record<string, Key> = {
      'rate-limit': 'errRateLimit',
      'not-found': 'errNotFound',
      auth: 'errAuth',
      network: 'errNetwork',
      'no-token': 'noToken',
    }
    const code = e instanceof DiscogsError ? e.code : message(e)
    searchError = map[code] ? t(map[code]) : message(e)
  }

  async function doSearch() {
    if (!query.trim()) return
    searchError = ''
    busy = 'search'
    try {
      if (hasToken()) {
        results = (await discogsSearch(query, false)).map((r) => ({
          key: `d${r.id}`,
          title: r.title,
          sub: [r.year, r.country, r.format?.slice(0, 3).join(', ')].filter(Boolean).join(' · '),
          sub2: [r.label?.[0], r.catno].filter(Boolean).join(' · '),
          thumb: r.thumb,
          count: 0,
          discogsId: r.id,
        }))
      } else {
        const found = (await searchVinyl(query, false)).map((r) => ({
          key: r.mbid,
          title: r.title,
          sub: [r.year, r.country, r.formats].filter(Boolean).join(' · '),
          sub2: [r.label, r.catno].filter(Boolean).join(' · '),
          thumb: r.thumb,
          count: r.trackCount,
          mbid: r.mbid,
        }))
        // les éditions qui ont exactement le bon nombre de pistes d'abord
        results = found.sort((a, b) => Number(b.count === rows.length) - Number(a.count === rows.length))
      }
      searched = true
    } catch (e) {
      showError(e)
    } finally {
      busy = ''
    }
  }

  async function open(key: string, get: () => Promise<Release>) {
    searchError = ''
    busy = key
    const at = current
    try {
      const r = await get()
      if (at === current && stage === 'album') await selectRelease(r)
    } catch (e) {
      showError(e)
    } finally {
      busy = ''
    }
  }

  function openUrl() {
    const mbid = parseMbUrl(urlInput)
    const p = mbid ? null : parseDiscogsUrl(urlInput)
    if (!mbid && !p) {
      searchError = t('badUrl')
      return
    }
    open('url', () =>
      mbid ? releaseFromMb(mbid, false) : p!.type === 'master' ? releaseFromMaster(p!.id) : getRelease(p!.id),
    )
  }

  async function selectRelease(r: Release) {
    const list = albumTracks(r)
    if (!list.length) {
      searchError = t('noSides')
      return
    }
    release = r
    tracks = list
    fields = albumFields(r, list)
    const readable = rows.filter((row) => row.info)
    const matches = matchFiles(
      readable.map((row) => ({
        name: row.item.name,
        title: row.info!.values.title,
        duration: row.info!.duration,
        track: row.info!.values.track,
        disc: row.info!.values.disc,
      })),
      list,
    )
    readable.forEach((row, i) => {
      assignTrack(row, matches[i].track)
      row.sure = matches[i].sure
    })
    summary = null
    stage = 'review'
    window.scrollTo({ top: 0 })

    setCover(null)
    appleArtwork = ''
    findAppleAlbum(fields.albumArtist, fields.album, list.length)
      .then((a) => {
        if (release === r) appleArtwork = a?.artwork ?? ''
      })
      .catch(() => {})
    const found = await fetchCover(r)
    if (found && release === r && !cover) {
      const bytes = await normalizeImage(found.bytes).catch(() => null)
      if (bytes && release === r) setCover(bytes, r.coverCandidates?.includes(found.url) ? 'Cover Art Archive' : 'Discogs')
    }
  }

  /** Sans fiche en ligne : on part des tags actuels. Les champs d'album ne sont remplis que s'ils sont communs. */
  function manual() {
    release = null
    tracks = []
    setCover(null)
    const values = rows.flatMap((r) => (r.info ? [r.info.values] : []))
    const common = (k: keyof AlbumFields) => (values.every((v) => v[k] === values[0]?.[k]) ? (values[0]?.[k] ?? '') : '')
    const next = emptyFields()
    for (const k of Object.keys(next) as (keyof AlbumFields)[]) next[k] = common(k)
    fields = next
    for (const row of rows) {
      row.include = !!row.info
      row.match = -1
      row.sure = false
      row.values = currentFields(row.item, row.info ?? undefined)
    }
    summary = null
    stage = 'review'
  }

  function assignTrack(row: Row, index: number) {
    row.match = index
    row.include = index >= 0
    row.sure = true
    const tr = tracks[index]
    row.values = tr
      ? { title: tr.title, artist: tr.artist, track: String(tr.number), trackTotal: String(tr.trackTotal), disc: String(tr.disc), isrc: tr.isrc }
      : currentFields(row.item, row.info ?? undefined)
    row.status = ''
  }

  // ---------- pochette ----------
  function setCover(bytes: ArrayBuffer | null, source = '') {
    if (coverUrl) URL.revokeObjectURL(coverUrl)
    cover = bytes
    coverSource = source
    coverUrl = bytes ? URL.createObjectURL(new Blob([bytes])) : ''
  }

  async function takeCover(key: string, source: string, get: () => Promise<ArrayBuffer | null>, errorKey: Key) {
    coverError = ''
    coverBusy = key
    try {
      const bytes = await get()
      if (!bytes) throw new Error('image')
      setCover(await normalizeImage(bytes), source)
      coverPicker = false
    } catch {
      coverError = t(errorKey)
    } finally {
      coverBusy = ''
    }
  }
  const coverFromFile = (f: File) =>
    takeCover('file', f.name, async () => (f.type.startsWith('image/') ? f.arrayBuffer() : null), 'coverBadFile')
  const pickCover = (o: CoverOption) => takeCover(o.key, o.source, () => fetchImage(o.urls), 'coverFetchFail')

  // ---------- 3. écriture ----------
  function valuesFor(row: Row): TagValues {
    const text = (v: unknown) => String(v ?? '')
    return {
      ...emptyValues(),
      ...fields,
      date: text(fields.date),
      title: row.values.title,
      artist: row.values.artist,
      track: text(row.values.track),
      trackTotal: row.values.trackTotal,
      disc: text(row.values.disc),
      discTotal: text(row.values.disc || fields.discTotal ? fields.discTotal : ''),
      isrc: row.values.isrc,
    }
  }

  async function write() {
    if (writing || !selected.length || duplicates.size) return
    confirming = false
    const todo = [...selected]
    const image = cover ? new Uint8Array(cover) : null
    const coverName = image && image[0] === 0x89 ? 'cover.png' : 'cover.jpg'
    const folders = new Set<string>()
    const result = { ok: 0, failed: 0, noEmbed: 0, covers: 0 }
    writing = { done: 0, total: todo.length }
    for (const row of todo) {
      try {
        const out = await writeAudio(await row.item.read(), valuesFor(row), image)
        await row.item.write(out.bytes)
        row.info = await readAudio(out.bytes)
        cache.set(row.item.id, { info: row.info })
        row.item.size = out.bytes.length
        row.status = 'ok'
        row.message = ''
        result.ok++
        if (!out.coverEmbedded) result.noEmbed++
        if (image && coverFile && row.item.writeCover && !folders.has(row.item.dir)) {
          folders.add(row.item.dir)
          if (await row.item.writeCover(coverName, image).catch(() => false)) result.covers++
        }
      } catch (e) {
        row.status = 'error'
        row.message = message(e)
        result.failed++
      }
      writing = { done: writing.done + 1, total: todo.length }
    }
    writing = null
    summary = result
    if (!result.failed) {
      groups[current].done = true
      groups = [...groups]
    }
  }

  function restart() {
    stage = 'pick'
    groups = []
    rows = []
    cache.clear()
    setCover(null)
    release = null
  }

  const duration = (s: number | null) =>
    s ? `${Math.floor(Math.round(s) / 60)}:${String(Math.round(s) % 60).padStart(2, '0')}` : '—'
  const trackLabel = (tr: AlbumTrack) =>
    `${Number(fields.discTotal) > 1 ? `${tr.disc}-` : ''}${String(tr.number).padStart(2, '0')} · ${tr.title} (${duration(tr.duration)})`
</script>

{#if stage !== 'pick'}
  <div class="context">
    <button class="chip" disabled={!!writing} onclick={restart}>↺ {t('tgOtherFiles')}</button>
    {#if groups.length > 1 && stage !== 'groups'}
      <button class="chip" disabled={!!writing} onclick={() => (stage = 'groups')}>☰ {t('tgAllAlbums')} ({groups.length})</button>
    {/if}
    {#if stage === 'review'}
      <button class="chip" disabled={!!writing} onclick={() => (stage = 'album')}>◉ {t('tgOtherAlbum')}</button>
    {/if}
  </div>
{/if}

<main>
  {#if loading}
    <section class="panel">
      <p><span class="spinner"></span> {t('tgReading')} {loading.done}/{loading.total}</p>
    </section>
  {:else if stage === 'pick'}
    <section class="panel">
      <h2>{t('tgPickTitle')}</h2>
      <p class="lead">{t('tgPickSub')}</p>
      {#if supported}
        <div class="modes">
          <button class="mode" onclick={() => pick('files')}>
            <span class="mode-ico">♪</span>
            <strong>{t('tgPickFiles')}</strong>
            <span class="muted small">{t('tgPickFilesSub')}</span>
          </button>
          <button class="mode" onclick={() => pick('folder')}>
            <span class="mode-ico">📁</span>
            <strong>{t('tgPickFolder')}</strong>
            <span class="muted small">{t('tgPickFolderSub')}</span>
          </button>
        </div>
        <p class="muted small">MP3 · FLAC · M4A · OGG · Opus · WAV</p>
      {:else}
        <p class="note">{t('tgUnsupported')}</p>
      {/if}
      {#if pickError}<p class="error">{pickError}</p>{/if}
    </section>
  {:else if stage === 'groups'}
    <section class="panel">
      <h2>{t('tgGroupsTitle')}</h2>
      <p class="lead">{t('tgGroupsSub')}</p>
      <ul class="filelist">
        {#each groups as g, i (`${g.dir}|${g.sub}`)}
          <li>
            <span class="fnum">{g.done ? '✓' : '♪'}</span>
            <span class="fname">
              <strong title={groupName(g)}>{groupName(g)}</strong>
              <span class="muted small">{g.items.length} {t('files')}</span>
            </span>
            <button class="ghost sm" onclick={() => openGroup(i)}>{g.done ? t('tgReopen') : t('open')}</button>
          </li>
        {/each}
      </ul>
    </section>
  {:else if stage === 'album'}
    <section class="panel">
      <h2>{t('albumTitle')}</h2>
      <p class="lead">{group ? groupName(group) : ''} — {rows.length} {t('files')}</p>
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
          <button class="primary" disabled={busy === 'url'}>{busy === 'url' ? '…' : t('open')}</button>
        </form>
      {/if}
      <div class="picker-foot">
        <button class="linkbtn" onclick={() => ((pasteMode = !pasteMode), (searchError = ''))}>
          {pasteMode ? t('searchToggle') : t('pasteToggle')}
        </button>
        <button class="linkbtn" onclick={manual}>✎ {t('tgManual')}</button>
      </div>
      {#if searchError}<p class="error">{searchError}</p>{/if}
      {#if !pasteMode && searched && !results.length}<p class="muted">{t('noResults')}</p>{/if}
      {#if !pasteMode && results.length}
        <ul class="results">
          {#each results as r (r.key)}
            <li>
              <button
                class:loading={busy === r.key}
                disabled={!!busy}
                onclick={() => open(r.key, () => (r.discogsId ? getRelease(r.discogsId) : releaseFromMb(r.mbid!, false)))}
              >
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
                  {#if r.count}<span class="small" class:ok={r.count === rows.length}>{r.count} {t('tracks')}</span>{/if}
                </span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  {:else}
    <section class="panel">
      <div class="head-row">
        <div>
          <h2>{t('tgReviewTitle')}</h2>
          <p class="lead">
            {t('tgReviewSub')}
            {#if release?.uri}<a class="src" href={release.uri} target="_blank" rel="noreferrer"
                >{release.source === 'musicbrainz' ? 'MusicBrainz' : 'Discogs'} ↗</a
              >{/if}
          </p>
        </div>
        {#if release}
          <span class="status" class:warn={doubtful > 0}>
            {doubtful > 0 ? `⚠ ${doubtful} ${t('tgToCheck')}` : `✓ ${selected.length}/${rows.length} ${t('tgMatched')}`}
          </span>
        {/if}
      </div>

      <fieldset class="plain" disabled={!!writing}>
        <div class="export">
          <div class="cover-col">
            <div
              class="cover"
              role="figure"
              ondragover={(e) => e.preventDefault()}
              ondrop={(e) => {
                e.preventDefault()
                const f = e.dataTransfer?.files?.[0]
                if (f) coverFromFile(f)
              }}
              title={t('coverDrop')}
            >
              {#if coverUrl}<img src={coverUrl} alt={t('cover')} />{:else}<span class="muted small">{t('tgCoverKeep')}</span>{/if}
            </div>
            {#if coverSource}<span class="muted small cover-src">{coverSource}</span>{/if}
            <button class="ghost sm" onclick={() => ((coverPicker = !coverPicker), (coverError = ''))}>🖼 {t('coverChange')}</button>
          </div>
          <div class="meta">
            <div class="row2">
              <label>{t('tgAlbumArtist')}<input bind:value={fields.albumArtist} /></label>
              <label>{t('album')}<input bind:value={fields.album} /></label>
            </div>
            <div class="row2">
              <label>{t('year')}<input inputmode="numeric" bind:value={fields.date} /></label>
              <label>{t('genre')}<input bind:value={fields.genre} /></label>
            </div>
            <div class="row2">
              <label>{t('tgLabel')}<input bind:value={fields.label} /></label>
              <label>{t('tgCatalog')}<input bind:value={fields.catalogNumber} /></label>
            </div>
            <div class="row2">
              <label>{t('tgBarcode')}<input inputmode="numeric" bind:value={fields.barcode} /></label>
              <label>{t('tgDiscTotal')}<input inputmode="numeric" bind:value={fields.discTotal} /></label>
            </div>
            <label class="check">
              <input type="checkbox" checked={fields.compilation === '1'} onchange={(e) => (fields.compilation = e.currentTarget.checked ? '1' : '')} />
              {t('tgCompilation')}
            </label>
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
                const f = e.currentTarget.files?.[0]
                if (f) coverFromFile(f)
                e.currentTarget.value = ''
              }}
            />
            <div class="picker-foot">
              {#if coverUrl}<button class="linkbtn" onclick={() => ((coverPicker = false), setCover(null))}>{t('tgCoverDontTouch')}</button>{/if}
              <span class="muted small">{t('coverDrop')}</span>
            </div>
            {#if coverBusy}<p class="muted small"><span class="spinner"></span> {t('loading')}</p>{/if}
            {#if coverError}<p class="error small">{coverError}</p>{/if}
          </div>
        {/if}
        {#if coverUrl && rows[0]?.item.writeCover}
          <label class="check"><input type="checkbox" bind:checked={coverFile} /> {t('tgCoverFile')}</label>
        {/if}

        <p class="note">{t('tgEmptyKeeps')}</p>

        <ul class="tagrows">
          {#each rows as row (row.item.id)}
            <li class:off={!row.include} class:doubt={row.include && ((row.match >= 0 && !row.sure) || duplicates.has(row.match))}>
              <div class="tr-head">
                <label class="check">
                  <input type="checkbox" bind:checked={row.include} disabled={!row.info} />
                  <span class="mono small tr-file" title="{row.item.dir}/{row.item.name}">{row.item.name}</span>
                </label>
                <span class="small">
                  {#if row.status === 'ok'}<span class="ok">✓ {t('tgWritten')}</span>
                  {:else if row.status === 'error'}<span class="error">✕ {row.message}</span>
                  {:else if row.error}<span class="error">{row.error}</span>
                  {:else if row.include && duplicates.has(row.match)}<span class="badge">{t('tgDuplicate')}</span>
                  {:else if row.include && row.match >= 0 && !row.sure}<span class="badge">{t('doubtful')}</span>
                  {:else if release && row.match < 0}<span class="muted">{t('tgUnmatched')}</span>{/if}
                </span>
              </div>
              {#if row.info}
                <p class="muted small tr-now">
                  {t('tgNow')} : {[row.info.values.track, row.info.values.title || t('tgNoTitle'), row.info.values.artist, row.info.values.album]
                    .filter(Boolean)
                    .join(' · ')} · {duration(row.info.duration)}{row.info.hasCover ? ' · 🖼' : ''}
                </p>
                {#if release}
                  <select value={row.match} onchange={(e) => assignTrack(row, Number(e.currentTarget.value))} aria-label={t('tgTrack')}>
                    <option value={-1}>— {t('tgNoTrack')} —</option>
                    {#each tracks as tr, i}<option value={i}>{trackLabel(tr)}</option>{/each}
                  </select>
                {/if}
                {#if row.include}
                  <div class="tr-fields">
                    <label class="narrow">{t('tgDisc')}<input inputmode="numeric" bind:value={row.values.disc} /></label>
                    <label class="narrow">{t('tgNumber')}<input inputmode="numeric" bind:value={row.values.track} /></label>
                    <label>{t('title')}<input bind:value={row.values.title} /></label>
                    <label>{t('artist')}<input bind:value={row.values.artist} /></label>
                  </div>
                {/if}
              {/if}
            </li>
          {/each}
        </ul>
        {#if missing.length}
          <details class="advanced">
            <summary>{missing.length} {t('tgMissing')}</summary>
            <ul class="mini">
              {#each missing as tr}<li>{trackLabel(tr)}</li>{/each}
            </ul>
          </details>
        {/if}
      </fieldset>

      <div class="cta tg-cta">
        {#if writing}
          <button class="primary big" disabled>{t('tgWriting')} {writing.done}/{writing.total}</button>
        {:else if confirming}
          <span>{t('tgConfirm')}</span>
          <button class="primary big" onclick={write}>{t('tgConfirmYes')} ({selected.length})</button>
          <button class="ghost" onclick={() => (confirming = false)}>{t('tgCancel')}</button>
        {:else}
          <button class="primary big" disabled={!selected.length || duplicates.size > 0} onclick={() => (confirming = true)}>
            🏷 {t('tgWrite')} ({selected.length})
          </button>
        {/if}
      </div>
      {#if duplicates.size}<p class="error">{t('tgDuplicateHelp')}</p>{/if}
      {#if summary}
        <div class="saved">
          <span class="ok">✓ {summary.ok} {t('tgDone')}</span>
          {#if summary.failed}<span class="error">{summary.failed} {t('tgFailed')}</span>{/if}
          {#if summary.covers}<span class="muted small">+ {summary.covers} × cover</span>{/if}
          {#if groups.length > 1}<button class="ghost sm" onclick={() => (stage = 'groups')}>{t('tgNextAlbum')} →</button>{/if}
        </div>
        {#if summary.noEmbed}<p class="note">{summary.noEmbed} {t('tgNoEmbed')}</p>{/if}
      {/if}
    </section>
  {/if}
</main>
