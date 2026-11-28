<script lang="ts">
  import { onDestroy, onMount } from 'svelte'
  import type { PlayerLike } from './audio'
  import { t } from './i18n.svelte'

  interface Props {
    /** audio mono basse résolution (pour dessiner) */
    pcm: Float32Array
    sr: number
    duration: number
    /** [début, coupe 1, …, coupe n-1, fin] */
    points: number[]
    /** coupe jugée sûre (par point) */
    confident: boolean[]
    /** positions proposées par la détection (pour « remettre l'automatique ») */
    auto: number[]
    /** positions des pistes (A1, A2…) : points.length - 1 éléments */
    labels: string[]
    anchors: ({ time: number; length: number } | null)[]
    candidates: number[]
    player: PlayerLike | null
    selected: number
    onmove: (i: number, time: number) => void
    onvalidate: (i: number) => void
  }

  let {
    pcm,
    sr,
    duration,
    points,
    confident,
    auto,
    labels,
    anchors,
    candidates,
    player,
    selected = $bindable(0),
    onmove,
    onvalidate,
  }: Props = $props()

  let root: HTMLDivElement
  let ovCanvas: HTMLCanvasElement
  let lpCanvas: HTMLCanvasElement
  let width = $state(600)
  let span = $state(15) // largeur de la loupe (s)
  let center = $state(0) // centre de la loupe (s)
  let playT = $state<number | null>(null)
  let dragging = $state<'ov' | 'lp' | null>(null)
  let snapped = $state(false)

  const last = $derived(points.length - 1)
  const fmt = (s: number, d = 1) => {
    const f = 10 ** d
    const v = Math.round(Math.max(0, s) * f) / f
    const m = Math.floor(v / 60)
    return `${m}:${(v - m * 60).toFixed(d).padStart(d ? 3 + d : 2, '0')}`
  }
  const pointLabel = (i: number) =>
    i === 0 ? `${t('edStartOf')} ${labels[0]}` : i === last ? `${t('edEndOf')} ${labels[last - 1]}` : `${labels[i - 1]} → ${labels[i]}`

  // ---------- aperçu : pics précalculés ----------
  const COLS = 4000
  const overview = $derived.by(() => {
    const out = new Float32Array(COLS)
    const per = pcm.length / COLS
    let peak = 1e-6
    for (let c = 0; c < COLS; c++) {
      let m = 0
      const a = Math.floor(c * per)
      const b = Math.min(pcm.length, Math.floor((c + 1) * per))
      for (let i = a; i < b; i += 4) {
        const v = Math.abs(pcm[i])
        if (v > m) m = v
      }
      out[c] = m
      if (m > peak) peak = m
    }
    for (let c = 0; c < COLS; c++) out[c] = Math.sqrt(out[c] / peak)
    return out
  })
  const globalPeak = $derived.by(() => {
    let m = 1e-6
    for (let i = 0; i < pcm.length; i += 8) {
      const v = Math.abs(pcm[i])
      if (v > m) m = v
    }
    return m
  })

  // la loupe suit la coupe sélectionnée
  $effect(() => {
    const p = points[selected]
    if (p === undefined) return
    if (!dragging) center = p
  })

  function css(name: string, fallback: string) {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback
  }

  function setup(c: HTMLCanvasElement, h: number) {
    const dpr = window.devicePixelRatio || 1
    c.width = Math.round(width * dpr)
    c.height = Math.round(h * dpr)
    c.style.width = width + 'px'
    c.style.height = h + 'px'
    const g = c.getContext('2d')!
    g.setTransform(dpr, 0, 0, dpr, 0, 0)
    g.clearRect(0, 0, width, h)
    return g
  }

  // ---------- dessin de l'aperçu ----------
  const OV_H = 92
  function drawOverview() {
    if (!ovCanvas) return
    const g = setup(ovCanvas, OV_H)
    const X = (s: number) => (s / duration) * width
    const accent = css('--accent', '#e8590c')
    const warn = css('--warn', '#d97706')
    const ok = css('--ok', '#2b8a3e')
    const fg = css('--fg', '#191714')
    const wave = css('--wave', '#c9c2b8')
    // bandes des pistes
    for (let k = 0; k < last; k++) {
      const a = X(points[k])
      const b = X(points[k + 1])
      g.fillStyle = accent
      g.globalAlpha = k % 2 ? 0.05 : 0.13
      g.fillRect(a, 0, b - a, OV_H)
      g.globalAlpha = 1
      if (b - a > 26) {
        g.fillStyle = fg
        g.font = '600 11px ui-sans-serif, system-ui, sans-serif'
        g.textAlign = 'center'
        g.fillText(labels[k], (a + b) / 2, 13)
      }
    }
    // forme d'onde
    g.fillStyle = wave
    const mid = OV_H / 2 + 6
    const amp = OV_H / 2 - 12
    for (let x = 0; x < width; x++) {
      const c0 = Math.floor((x / width) * COLS)
      const c1 = Math.max(c0 + 1, Math.floor(((x + 1) / width) * COLS))
      let m = 0
      for (let c = c0; c < c1; c++) if (overview[c] > m) m = overview[c]
      const h = Math.max(1, m * amp)
      g.fillRect(x, mid - h, 1, h * 2)
    }
    // extraits de l'original reconnus
    g.fillStyle = ok
    for (const an of anchors) if (an) g.fillRect(X(an.time), OV_H - 4, Math.max(2, X(an.time + an.length) - X(an.time)), 4)
    // repères
    points.forEach((p, i) => {
      const x = Math.round(X(p)) + 0.5
      const sel = i === selected
      g.strokeStyle = sel ? fg : confident[i] ? accent : warn
      g.lineWidth = sel ? 3 : 2
      g.beginPath()
      g.moveTo(x, 0)
      g.lineTo(x, OV_H)
      g.stroke()
      if (!confident[i]) {
        g.fillStyle = warn
        g.beginPath()
        g.arc(x, OV_H - 10, 4, 0, Math.PI * 2)
        g.fill()
      }
    })
    // loupe : zone visible
    g.strokeStyle = fg
    g.globalAlpha = 0.35
    g.lineWidth = 1
    g.strokeRect(X(center - span / 2), 0.5, X(span), OV_H - 1)
    g.globalAlpha = 1
    if (playT !== null) {
      g.fillStyle = fg
      g.fillRect(X(playT), 0, 1.5, OV_H)
    }
  }

  // ---------- dessin de la loupe ----------
  const LP_H = 150
  const lpFrom = $derived(Math.max(0, Math.min(duration - span, center - span / 2)))
  function drawLoupe() {
    if (!lpCanvas) return
    const g = setup(lpCanvas, LP_H)
    const from = lpFrom
    const X = (s: number) => ((s - from) / span) * width
    const accent = css('--accent', '#e8590c')
    const warn = css('--warn', '#d97706')
    const fg = css('--fg', '#191714')
    const muted = css('--muted', '#77716a')
    const wave = css('--wave', '#c9c2b8')
    const line = css('--line', '#e7e2da')
    const ok = css('--ok', '#2b8a3e')
    const p = points[selected]
    // pistes de part et d'autre
    for (let k = 0; k < last; k++) {
      const a = Math.max(0, X(points[k]))
      const b = Math.min(width, X(points[k + 1]))
      if (b <= a) continue
      g.fillStyle = accent
      g.globalAlpha = k % 2 ? 0.05 : 0.12
      g.fillRect(a, 0, b - a, LP_H)
      g.globalAlpha = 1
    }
    // graduations (secondes)
    const step = span <= 8 ? 1 : span <= 20 ? 2 : 5
    g.fillStyle = muted
    g.font = '10px ui-monospace, monospace'
    g.textAlign = 'center'
    for (let s = Math.ceil(from / step) * step; s <= from + span; s += step) {
      const x = X(s)
      g.fillStyle = line
      g.fillRect(x, LP_H - 16, 1, 5)
      g.fillStyle = muted
      g.fillText(fmt(s, 0), x, LP_H - 3)
    }
    // forme d'onde détaillée (échelle racine : les passages calmes restent visibles)
    const mid = (LP_H - 18) / 2 + 8
    const amp = (LP_H - 18) / 2 - 10
    g.fillStyle = wave
    const s0 = Math.floor(from * sr)
    const per = (span * sr) / width
    for (let x = 0; x < width; x++) {
      const a = s0 + Math.floor(x * per)
      const b = Math.min(pcm.length, s0 + Math.floor((x + 1) * per))
      let m = 0
      for (let i = a; i < b; i++) {
        const v = Math.abs(pcm[i])
        if (v > m) m = v
      }
      const h = Math.max(0.5, Math.sqrt(m / globalPeak) * amp)
      g.fillRect(x, mid - h, 1, h * 2)
    }
    // frontières possibles (aimants)
    g.fillStyle = muted
    for (const c of candidates) {
      const x = X(c)
      if (x < 0 || x > width) continue
      g.beginPath()
      g.moveTo(x - 4, 0)
      g.lineTo(x + 4, 0)
      g.lineTo(x, 6)
      g.fill()
    }
    // extraits reconnus
    g.fillStyle = ok
    for (const an of anchors) {
      if (!an) continue
      const a = Math.max(0, X(an.time))
      const b = Math.min(width, X(an.time + an.length))
      if (b > a) g.fillRect(a, LP_H - 22, b - a, 3)
    }
    // autres repères (fins)
    points.forEach((q, i) => {
      if (i === selected) return
      const x = X(q)
      if (x < -2 || x > width + 2) return
      g.fillStyle = confident[i] ? accent : warn
      g.fillRect(Math.round(x) - 1, 0, 2, LP_H - 18)
    })
    // repère sélectionné : poignée + étiquettes des deux côtés
    const x = Math.round(X(p))
    const col = confident[selected] ? accent : warn
    g.fillStyle = col
    g.fillRect(x - 1.5, 0, 3, LP_H - 18)
    g.beginPath()
    g.roundRect(x - 9, 0, 18, 16, 4)
    g.fill()
    g.fillStyle = '#fff'
    g.font = '700 11px ui-sans-serif, system-ui, sans-serif'
    g.fillText('⇔', x, 12)
    g.font = '600 12px ui-sans-serif, system-ui, sans-serif'
    g.fillStyle = fg
    if (selected > 0) {
      g.textAlign = 'right'
      g.fillText(`◀ ${labels[selected - 1]}`, x - 14, 30)
    }
    if (selected < last) {
      g.textAlign = 'left'
      g.fillText(`${labels[selected]} ▶`, x + 14, 30)
    }
    if (snapped && dragging) {
      g.fillStyle = col
      g.textAlign = 'center'
      g.fillText('🧲', x, 48)
    }
    if (playT !== null && playT >= from && playT <= from + span) {
      g.fillStyle = fg
      g.fillRect(X(playT), 0, 1.5, LP_H - 18)
    }
  }

  $effect(() => {
    // dépendances : tout ce qui change le dessin
    void [points, selected, confident, width, center, span, playT, anchors, labels, overview, dragging, snapped]
    drawOverview()
    drawLoupe()
  })

  // ---------- interactions ----------
  function clampAt(i: number, time: number) {
    const lo = i === 0 ? 0 : points[i - 1] + 0.3
    const hi = i === last ? duration : points[i + 1] - 0.3
    return Math.min(hi, Math.max(lo, time))
  }

  function move(i: number, time: number) {
    onmove(i, clampAt(i, time))
  }

  function select(i: number) {
    selected = Math.max(0, Math.min(last, i))
    root?.focus({ preventScroll: true })
  }

  function snap(time: number, pxPerSec: number, free: boolean) {
    snapped = false
    if (free) return time
    let best = time
    let bestD = 8 / pxPerSec // 8 px
    for (const c of candidates) {
      const d = Math.abs(c - time)
      if (d < bestD) {
        bestD = d
        best = c
        snapped = true
      }
    }
    return best
  }

  function ovTime(e: PointerEvent) {
    const r = ovCanvas.getBoundingClientRect()
    return ((e.clientX - r.left) / r.width) * duration
  }
  function lpTime(e: PointerEvent) {
    const r = lpCanvas.getBoundingClientRect()
    return lpFrom + ((e.clientX - r.left) / r.width) * span
  }

  function ovDown(e: PointerEvent) {
    const time = ovTime(e)
    const pxPerSec = width / duration
    // le repère le plus proche
    let near = 0
    points.forEach((p, i) => {
      if (Math.abs(p - time) < Math.abs(points[near] - time)) near = i
    })
    select(near)
    if (Math.abs(points[near] - time) * pxPerSec <= 10) {
      dragging = 'ov'
      ovCanvas.setPointerCapture(e.pointerId)
    }
  }
  function ovMove(e: PointerEvent) {
    const r = ovCanvas.getBoundingClientRect()
    const time = ovTime(e)
    const near = points.some((p) => Math.abs(p - time) * (r.width / duration) <= 10)
    ovCanvas.style.cursor = dragging === 'ov' || near ? 'ew-resize' : 'pointer'
    if (dragging !== 'ov') return
    move(selected, time)
    center = points[selected]
  }

  function lpDown(e: PointerEvent) {
    dragging = 'lp'
    lpCanvas.setPointerCapture(e.pointerId)
    move(selected, snap(lpTime(e), width / span, e.shiftKey))
  }
  function lpMove(e: PointerEvent) {
    if (dragging !== 'lp') return
    move(selected, snap(lpTime(e), width / span, e.shiftKey))
  }
  function up() {
    dragging = null
    snapped = false
    center = points[selected]
  }

  function nudge(d: number) {
    move(selected, points[selected] + d)
  }

  function listen() {
    if (!player) return
    if (player.playing) {
      player.stop()
      return
    }
    const p = points[selected]
    if (selected === 0) player.playRange(p, p + 6)
    else if (selected === last) player.playRange(p - 6, p + 1)
    else player.playRange(p - 4, p + 3)
  }
  function listenStart() {
    if (!player || selected >= last) return
    player.playRange(points[selected], points[selected] + 8)
  }

  const doubtful = $derived(confident.map((c, i) => (c ? -1 : i)).filter((i) => i >= 0))
  function nextDoubt() {
    const n = doubtful.find((i) => i > selected) ?? doubtful[0]
    if (n !== undefined) select(n)
  }

  function onKey(e: KeyboardEvent) {
    const tag = (e.target as HTMLElement).tagName
    if (tag === 'INPUT' || tag === 'TEXTAREA') return
    if (e.key === 'ArrowLeft') nudge(e.shiftKey ? -1 : -0.1)
    else if (e.key === 'ArrowRight') nudge(e.shiftKey ? 1 : 0.1)
    else if (e.key === 'PageUp' || e.key === '[') select(selected - 1)
    else if (e.key === 'PageDown' || e.key === ']') select(selected + 1)
    else if (e.key === ' ') listen()
    else if (e.key === 'Enter') onvalidate(selected)
    else return
    e.preventDefault()
  }

  // ---------- tête de lecture ----------
  let raf = 0
  function tick() {
    playT = player?.time ?? null
    raf = requestAnimationFrame(tick)
  }
  let ro: ResizeObserver
  onMount(() => {
    ro = new ResizeObserver(() => (width = Math.max(200, Math.floor(root.clientWidth))))
    ro.observe(root)
    raf = requestAnimationFrame(tick)
    root.focus({ preventScroll: true })
    // première coupe à vérifier, sinon la première coupe entre deux pistes
    if (doubtful.length) selected = doubtful[0]
    else if (last > 1 && selected === 0) selected = 1
  })
  onDestroy(() => {
    cancelAnimationFrame(raf)
    ro?.disconnect()
    player?.stop()
  })

  const moved = $derived(Math.abs(points[selected] - auto[selected]) > 0.05)
  const isPlaying = $derived(playT !== null)
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div class="editor" bind:this={root} tabindex="0" onkeydown={onKey} role="application" aria-label={t('edAria')}>
  <canvas
    bind:this={ovCanvas}
    class="ov"
    onpointerdown={ovDown}
    onpointermove={ovMove}
    onpointerup={up}
    onpointercancel={up}
  ></canvas>

  <div class="nav">
    <button class="ghost" disabled={selected === 0} onclick={() => select(selected - 1)} aria-label={t('edPrev')}>◀</button>
    <div class="where">
      <span class="muted small">{t('edCut')} {selected + 1}/{points.length}</span>
      <strong>{pointLabel(selected)}</strong>
      <span class="mono">{fmt(points[selected])}</span>
      {#if !confident[selected]}<span class="tag warn">⚠ {t('doubtful')}</span>{/if}
    </div>
    <button class="ghost" disabled={selected === last} onclick={() => select(selected + 1)} aria-label={t('edNext')}>▶</button>
  </div>

  <canvas
    bind:this={lpCanvas}
    class="lp"
    onpointerdown={lpDown}
    onpointermove={lpMove}
    onpointerup={up}
    onpointercancel={up}
  ></canvas>

  <div class="tools">
    <div class="group">
      <button class="ghost sm" onclick={() => nudge(-1)}>−1 s</button>
      <button class="ghost sm" onclick={() => nudge(-0.1)}>−0,1</button>
      <button class="ghost sm" onclick={() => nudge(0.1)}>+0,1</button>
      <button class="ghost sm" onclick={() => nudge(1)}>+1 s</button>
    </div>
    <div class="group">
      <button class="primary sm" onclick={listen}>{isPlaying ? '■ ' + t('edStop') : '▶ ' + t('edListen')}</button>
      {#if selected < last}<button class="ghost sm" onclick={listenStart}>▶ {t('edStartOf')} {labels[selected]}</button>{/if}
    </div>
    <div class="group">
      {#if !confident[selected]}<button class="ghost sm ok" onclick={() => onvalidate(selected)}>✓ {t('edValidate')}</button>{/if}
      {#if moved}<button class="ghost sm" onclick={() => onmove(selected, auto[selected])}>↺ {t('edAuto')}</button>{/if}
      {#if doubtful.length && (doubtful.length > 1 || doubtful[0] !== selected)}
        <button class="ghost sm warnbtn" onclick={nextDoubt}>⚠ {t('edNextDoubt')} ({doubtful.length})</button>
      {/if}
    </div>
    <div class="group zoom" role="group" aria-label={t('zoom')}>
      {#each [6, 15, 40] as z}
        <button class="sm" class:on={span === z} onclick={() => (span = z)}>{z} s</button>
      {/each}
    </div>
  </div>
  <p class="hint muted small">{t('edHint')}</p>
</div>

<style>
  .editor {
    outline: none;
    border-radius: 12px;
  }
  .editor:focus-visible {
    box-shadow: 0 0 0 2px var(--accent);
  }
  canvas {
    display: block;
    border-radius: 10px;
    background: var(--sunken);
    touch-action: none;
  }
  .ov {
    cursor: pointer;
  }
  .lp {
    cursor: crosshair;
  }
  .nav {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 12px 0 8px;
  }
  .nav button {
    width: 40px;
    height: 40px;
    padding: 0;
    flex-shrink: 0;
  }
  .where {
    flex: 1;
    display: flex;
    align-items: baseline;
    justify-content: center;
    gap: 10px;
    flex-wrap: wrap;
    text-align: center;
  }
  .where strong {
    font-size: 17px;
  }
  .tag.warn {
    font-size: 12px;
    font-weight: 700;
    color: var(--warn);
  }
  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 10px 16px;
    margin-top: 10px;
    align-items: center;
  }
  .group {
    display: flex;
    gap: 4px;
    flex-wrap: wrap;
  }
  .zoom {
    margin-left: auto;
    background: var(--sunken);
    border-radius: 8px;
    padding: 2px;
  }
  .zoom button {
    background: transparent;
    color: var(--muted);
    border: 0;
  }
  .zoom button.on {
    background: var(--panel);
    color: var(--fg);
  }
  .ok {
    color: var(--ok);
    border-color: var(--ok);
  }
  .warnbtn {
    color: var(--warn);
  }
  .hint {
    margin-top: 10px;
  }
</style>
