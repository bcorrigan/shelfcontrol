<template>
  <v-dialog
    :model-value="modelValue"
    fullscreen
    transition="dialog-bottom-transition"
    @update:model-value="emit('update:modelValue', $event)"
  >
    <v-card class="reader-shell" :style="{ background: activeTheme.bg, color: activeTheme.fg }">
      <!-- Top Reader Toolbar -->
      <v-toolbar density="compact" color="grey-darken-4" theme="dark" class="flex-shrink-0">
        <v-btn
          icon="mdi-format-list-bulleted"
          :color="tocOpen ? 'amber' : undefined"
          title="Table of contents"
          @click="tocOpen = !tocOpen"
        />

        <div class="reader-title-wrap mx-2">
          <div class="text-subtitle-2 font-weight-bold text-truncate">
            {{ book?.title || 'Book Preview' }}
          </div>
          <div class="text-caption text-grey-lighten-1 text-truncate">
            <span v-if="book?.creator">{{ book.creator }}</span>
            <span v-if="book?.creator && currentChapter"> · </span>
            <span v-if="currentChapter">{{ currentChapter }}</span>
          </div>
        </div>

        <v-spacer />

        <!-- Font Size Controls -->
        <div class="d-none d-sm-flex align-center mr-1">
          <v-btn
            icon="mdi-format-font-size-decrease"
            size="small"
            title="Decrease font size"
            :disabled="fontSize <= 80"
            @click="adjustFontSize(-10)"
          />
          <span class="text-caption px-1" style="min-width: 38px; text-align: center">
            {{ fontSize }}%
          </span>
          <v-btn
            icon="mdi-format-font-size-increase"
            size="small"
            title="Increase font size"
            :disabled="fontSize >= 180"
            @click="adjustFontSize(10)"
          />
        </div>

        <!-- Theme Toggle (Light / Sepia / Dark) -->
        <v-btn
          :icon="activeTheme.icon"
          size="small"
          :title="`Theme: ${activeTheme.label} (click to switch)`"
          @click="cycleTheme"
        />

        <!-- Flow Toggle (Paginated / Scrolled) -->
        <v-btn
          :icon="flow === 'paginated' ? 'mdi-book-open-page-variant-outline' : 'mdi-arrow-up-down'"
          size="small"
          :title="flow === 'paginated' ? 'Paginated view (click for scrolled)' : 'Scrolled view (click for paginated)'"
          @click="toggleFlow"
        />

        <!-- Download EPUB -->
        <v-btn
          v-if="book"
          icon="mdi-download"
          size="small"
          title="Download EPUB"
          @click="downloadBook"
        />

        <v-btn
          icon="mdi-close"
          size="small"
          title="Close reader (Esc)"
          @click="close"
        />
      </v-toolbar>

      <!-- Main Body: Collapsible ToC Sidebar + Foliate Reading Stage -->
      <div class="reader-body">
        <aside
          v-if="tocOpen"
          class="reader-toc"
          :class="{ 'reader-toc--dark': themeName === 'dark' }"
        >
          <div class="reader-toc-header d-flex align-center justify-space-between px-3 py-2">
            <span class="text-overline font-weight-bold">Table of Contents</span>
            <v-btn
              icon="mdi-close"
              size="x-small"
              variant="text"
              class="d-md-none"
              @click="tocOpen = false"
            />
          </div>
          <v-divider />

          <div v-if="flatToc.length" class="reader-toc-list">
            <button
              v-for="(item, idx) in flatToc"
              :key="idx"
              type="button"
              class="reader-toc-item"
              :class="{ 'reader-toc-item--active': isActiveToc(item) }"
              :style="{ paddingLeft: `${12 + item.depth * 14}px` }"
              @click="goToToc(item)"
            >
              {{ item.label }}
            </button>
          </div>
          <div v-else class="pa-4 text-caption text-medium-emphasis">
            {{ loading ? 'Loading contents…' : 'No table of contents in this book.' }}
          </div>
        </aside>

        <div class="reader-stage" @wheel="handleWheel">
          <foliate-view ref="foliateViewRef" class="foliate-view" />

          <!-- Subtle side arrows in paginated mode -->
          <template v-if="!loading && !errorMsg && flow === 'paginated'">
            <button
              type="button"
              class="reader-nav-edge reader-nav-edge--left"
              title="Previous page (Left Arrow)"
              @click="prevPage"
            >
              <v-icon icon="mdi-chevron-left" size="28" />
            </button>
            <button
              type="button"
              class="reader-nav-edge reader-nav-edge--right"
              title="Next page (Right Arrow)"
              @click="nextPage"
            >
              <v-icon icon="mdi-chevron-right" size="28" />
            </button>
          </template>

          <!-- Loading Overlay -->
          <div v-if="loading" class="reader-overlay">
            <v-progress-circular indeterminate color="amber-darken-3" size="48" class="mb-3" />
            <div class="text-body-2">Loading book…</div>
          </div>

          <!-- Error Overlay -->
          <div v-else-if="errorMsg" class="reader-overlay pa-4">
            <v-alert type="error" variant="tonal" max-width="480" class="mb-3">
              {{ errorMsg }}
            </v-alert>
            <div class="d-flex ga-2">
              <v-btn variant="tonal" prepend-icon="mdi-refresh" @click="loadBook">
                Retry
              </v-btn>
              <v-btn
                v-if="book"
                variant="outlined"
                prepend-icon="mdi-download"
                @click="downloadBook"
              >
                Download EPUB
              </v-btn>
            </div>
          </div>
        </div>
      </div>

      <!-- Bottom Navigation / Progress Footer -->
      <div
        class="reader-footer d-flex align-center ga-3 px-3 py-1 flex-shrink-0"
        :class="{ 'reader-footer--dark': themeName === 'dark' }"
      >
        <v-btn
          variant="text"
          size="small"
          prepend-icon="mdi-chevron-left"
          :disabled="loading || !!errorMsg"
          @click="prevPage"
        >
          Prev
        </v-btn>

        <input
          type="range"
          min="0"
          max="1"
          step="0.001"
          class="reader-slider"
          :disabled="loading || !!errorMsg"
          :value="draggingFraction ?? fraction"
          @input="onSliderInput"
          @change="onSliderChange"
        >

        <span class="text-caption reader-progress-label">
          {{ progressLabel }}
        </span>

        <v-btn
          variant="text"
          size="small"
          append-icon="mdi-chevron-right"
          :disabled="loading || !!errorMsg"
          @click="nextPage"
        >
          Next
        </v-btn>
      </div>
    </v-card>
  </v-dialog>
</template>

<script setup>
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import 'foliate-js/view.js'
import { api } from '../api'

const THEMES = {
  light: {
    label: 'Light',
    icon: 'mdi-white-balance-sunny',
    bg: '#ffffff',
    fg: '#1a1a1a',
    link: '#1565c0',
  },
  sepia: {
    label: 'Sepia',
    icon: 'mdi-book-open-variant',
    bg: '#f8f2e4',
    fg: '#3b2f20',
    link: '#8d4b16',
  },
  dark: {
    label: 'Dark',
    icon: 'mdi-weather-night',
    bg: '#1c1d20',
    fg: '#e2e4e9',
    link: '#8ab4f8',
  },
}
const THEME_ORDER = ['light', 'sepia', 'dark']

const props = defineProps({
  modelValue: {
    type: Boolean,
    default: false,
  },
  book: {
    type: Object,
    default: null,
  },
})

const emit = defineEmits(['update:modelValue'])

const foliateViewRef = ref(null)
const loading = ref(false)
const errorMsg = ref(null)
const tocOpen = ref(false)
const flatToc = ref([])
const activeTocHref = ref(null)
const currentChapter = ref('')
const fraction = ref(0)
const draggingFraction = ref(null)
const locationText = ref('')
const fontSize = ref(110)
const flow = ref('scrolled')
const themeName = ref('light')

let abortController = null
let loadSeq = 0
let boundView = null
let lastWheelTurn = 0
let lastMidScrollAt = 0

const activeTheme = computed(() => THEMES[themeName.value])

const progressLabel = computed(() => {
  const f = draggingFraction.value ?? fraction.value
  const pct = `${Math.round(f * 100)}%`
  return locationText.value ? `${pct} · ${locationText.value}` : pct
})

function buildReaderCSS() {
  const theme = THEMES[themeName.value]
  return `
    @namespace epub "http://www.idpf.org/2007/ops";
    html {
      color-scheme: ${themeName.value === 'dark' ? 'dark' : 'light'};
      background: ${theme.bg} !important;
      color: ${theme.fg} !important;
      font-size: ${fontSize.value}% !important;
    }
    body {
      background: transparent !important;
      color: ${theme.fg} !important;
      line-height: 1.55;
    }
    a:link {
      color: ${theme.link};
    }
    p, li, blockquote, dd {
      line-height: 1.55;
    }
    pre {
      white-space: pre-wrap !important;
    }
    img, svg, video {
      max-width: 100% !important;
    }
  `
}

function applyReaderSettings() {
  const view = foliateViewRef.value
  if (!view?.renderer) return
  view.renderer.setAttribute('flow', flow.value)
  view.renderer.setStyles?.(buildReaderCSS())
}

function flattenToc(items, depth = 0, out = []) {
  if (!Array.isArray(items)) return out
  for (const item of items) {
    if (item?.label) {
      out.push({
        label: item.label.trim(),
        href: item.href || null,
        depth,
      })
    }
    if (item?.subitems?.length) {
      flattenToc(item.subitems, depth + 1, out)
    }
  }
  return out
}

function isActiveToc(item) {
  if (!activeTocHref.value || !item.href) return false
  return activeTocHref.value === item.href
}

async function isEmptySplitStub(doc) {
  if (!doc?.body) return false
  if ((doc.body.textContent || '').trim().length > 0) return false
  const imgs = Array.from(doc.querySelectorAll('img'))
  await Promise.all(
    imgs.map((img) => (img.complete ? null : img.decode().catch(() => {}))),
  )
  const hasLargeMedia = Array.from(doc.querySelectorAll('img, svg, canvas, video')).some((el) => {
    const h = Math.max(el.naturalHeight || 0, el.getBoundingClientRect?.().height || 0)
    return h >= 180
  })
  if (hasLargeMedia) return false
  const height = doc.documentElement?.scrollHeight || doc.body.scrollHeight || 0
  return height < 220
}

async function skipEmptyStubIfNeeded(view, seq, dir = 1) {
  for (let i = 0; i < 2; i += 1) {
    if (seq !== loadSeq || !view?.renderer) return
    const current = view.renderer.getContents?.()?.[0]
    if (!current?.doc || !(await isEmptySplitStub(current.doc))) return
    const sections = view.book?.sections || []
    if (current.index == null) return
    if (dir > 0) {
      if (current.index + 1 >= sections.length) return
      await view.renderer.nextSection?.()
    } else {
      if (current.index <= 0) return
      await view.prev?.()
    }
  }
}

async function goToToc(item) {
  const view = foliateViewRef.value
  if (!item.href || !view) return
  const seq = loadSeq
  try {
    await view.goTo(item.href)
    await skipEmptyStubIfNeeded(view, seq)
  } catch (e) {
    console.error(e)
  }
  if (window.innerWidth < 960) {
    tocOpen.value = false
  }
}

function prevPage() {
  const view = foliateViewRef.value
  if (!view) return
  const seq = loadSeq
  const p = flow.value === 'paginated' ? view.goLeft?.() : view.prev?.()
  Promise.resolve(p)
    .then(() => skipEmptyStubIfNeeded(view, seq, -1))
    .catch((e) => console.error(e))
}

function nextPage() {
  const view = foliateViewRef.value
  if (!view) return
  const seq = loadSeq
  const p = flow.value === 'paginated' ? view.goRight?.() : view.next?.()
  Promise.resolve(p)
    .then(() => skipEmptyStubIfNeeded(view, seq, 1))
    .catch((e) => console.error(e))
}

function adjustFontSize(delta) {
  fontSize.value = Math.min(180, Math.max(80, fontSize.value + delta))
  applyReaderSettings()
}

function toggleFlow() {
  flow.value = flow.value === 'paginated' ? 'scrolled' : 'paginated'
  applyReaderSettings()
}

function cycleTheme() {
  const idx = THEME_ORDER.indexOf(themeName.value)
  themeName.value = THEME_ORDER[(idx + 1) % THEME_ORDER.length]
  applyReaderSettings()
}

function onSliderInput(event) {
  draggingFraction.value = parseFloat(event.target.value)
}

function onSliderChange(event) {
  const target = parseFloat(event.target.value)
  draggingFraction.value = null
  if (!Number.isNaN(target) && foliateViewRef.value) {
    foliateViewRef.value.goToFraction(target).catch((e) => console.error(e))
  }
}

function handleKeydown(event) {
  if (!props.modelValue) return
  if (event.key === 'Escape') {
    event.preventDefault()
    close()
    return
  }
  if (loading.value || errorMsg.value) return
  if (event.key === 'ArrowLeft') {
    event.preventDefault()
    prevPage()
  } else if (event.key === 'ArrowRight') {
    event.preventDefault()
    nextPage()
  } else if (flow.value === 'paginated' && event.key === 'PageUp') {
    event.preventDefault()
    prevPage()
  } else if (flow.value === 'paginated' && event.key === 'PageDown') {
    event.preventDefault()
    nextPage()
  }
}

function handleWheel(event) {
  if (!props.modelValue || loading.value || errorMsg.value) return
  if (event.ctrlKey) return
  const view = foliateViewRef.value
  if (!view?.renderer) return

  if (flow.value === 'paginated') {
    const delta = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY
    if (Math.abs(delta) < 10) return
    event.preventDefault()
    const now = Date.now()
    if (now - lastWheelTurn < 250) return
    lastWheelTurn = now
    if (delta > 0) {
      nextPage()
    } else {
      prevPage()
    }
    return
  }

  // Scrolled mode: advance to next/previous section when scrolling past section edges
  const dy = event.deltaY
  if (Math.abs(dy) < 4) return
  const renderer = view.renderer
  const atTop = renderer.start <= 1
  const atBottom = renderer.viewSize - renderer.end <= 2
  const fitsOnScreen = renderer.viewSize <= renderer.size + 2
  const now = Date.now()

  if ((dy > 0 && !atBottom) || (dy < 0 && !atTop)) {
    lastMidScrollAt = now
    return
  }

  // Brief pause after reaching the edge so momentum scroll doesn't accidentally skip chapters
  if (!fitsOnScreen && now - lastMidScrollAt < 350) return
  if (Math.abs(dy) < 15) return
  if (now - lastWheelTurn < 400) return

  const current = renderer.getContents?.()?.[0]
  const sections = view.book?.sections || []
  if (current?.index == null) return

  if (dy > 0) {
    const hasNext = sections.slice(current.index + 1).some((s) => s.linear !== 'no')
    if (!hasNext) return
    event.preventDefault()
    lastWheelTurn = now
    const seq = loadSeq
    Promise.resolve(renderer.nextSection?.())
      .then(() => skipEmptyStubIfNeeded(view, seq))
      .catch((e) => console.error(e))
  } else {
    const hasPrev = sections.slice(0, current.index).some((s) => s.linear !== 'no')
    if (!hasPrev) return
    event.preventDefault()
    lastWheelTurn = now
    const seq = loadSeq
    Promise.resolve(view.prev?.())
      .then(() => skipEmptyStubIfNeeded(view, seq, -1))
      .catch((e) => console.error(e))
  }
}

function onViewLoad({ detail }) {
  detail?.doc?.addEventListener('keydown', handleKeydown)
  detail?.doc?.addEventListener('wheel', handleWheel, { passive: false })
}

function onViewRelocate({ detail }) {
  if (!detail) return
  if (typeof detail.fraction === 'number' && !Number.isNaN(detail.fraction)) {
    fraction.value = detail.fraction
  }
  if (detail.tocItem) {
    activeTocHref.value = detail.tocItem.href || null
    currentChapter.value = detail.tocItem.label?.trim() || ''
  }
  if (detail.pageItem?.label) {
    locationText.value = `Page ${detail.pageItem.label}`
  } else if (detail.location?.current != null && detail.location?.total) {
    locationText.value = `Loc ${detail.location.current} / ${detail.location.total}`
  } else {
    locationText.value = ''
  }
}

function attachViewListeners(view) {
  if (boundView === view) return
  detachViewListeners()
  if (!view) return
  view.addEventListener('load', onViewLoad)
  view.addEventListener('relocate', onViewRelocate)
  boundView = view
}

function detachViewListeners() {
  if (!boundView) return
  boundView.removeEventListener('load', onViewLoad)
  boundView.removeEventListener('relocate', onViewRelocate)
  boundView = null
}

function cleanupBook() {
  loadSeq += 1
  if (abortController) {
    abortController.abort()
    abortController = null
  }
  if (foliateViewRef.value) {
    try {
      foliateViewRef.value.close()
    } catch { /* ignore */ }
  }
  flatToc.value = []
  activeTocHref.value = null
  currentChapter.value = ''
  fraction.value = 0
  draggingFraction.value = null
  locationText.value = ''
  errorMsg.value = null
  loading.value = false
}

async function loadBook() {
  const view = foliateViewRef.value
  const book = props.book
  if (!props.modelValue || !book || !view) return

  cleanupBook()
  const seq = ++loadSeq
  loading.value = true
  errorMsg.value = null
  attachViewListeners(view)

  abortController = new AbortController()
  try {
    const response = await api.get(`/api/book/${book.id}.epub`, {
      responseType: 'blob',
      signal: abortController.signal,
    })
    if (seq !== loadSeq) return

    const file = new File([response.data], `${book.id}.epub`, {
      type: 'application/epub+zip',
    })
    await view.open(file)
    if (seq !== loadSeq) return

    view.book?.transformTarget?.addEventListener('data', ({ detail }) => {
      detail.data = Promise.resolve(detail.data).catch((err) => {
        console.warn(`Skipped unreadable resource ${detail.name}:`, err)
        return ''
      })
    })

    flatToc.value = flattenToc(view.book?.toc)
    tocOpen.value = window.innerWidth >= 1024 && flatToc.value.length > 0

    applyReaderSettings()
    try {
      await view.init({ showTextStart: true })
    } catch {
      /* fallback below */
    }
    if (seq === loadSeq && !view.lastLocation && view.book?.sections?.length) {
      await view.goTo(0)
    }
    await skipEmptyStubIfNeeded(view, seq)
  } catch (err) {
    if (err?.code === 'ERR_CANCELED' || err?.name === 'AbortError' || seq !== loadSeq) {
      return
    }
    console.error('Failed to open EPUB:', err)
    errorMsg.value = `Could not open book preview: ${err?.message || 'Unsupported or corrupt EPUB'}`
  } finally {
    if (seq === loadSeq) {
      loading.value = false
    }
  }
}

function close() {
  emit('update:modelValue', false)
}

function downloadBook() {
  const book = props.book
  if (!book) return
  api
    .get(`/api/book/${book.id}`, { responseType: 'arraybuffer' })
    .then((response) => {
      const url = window.URL.createObjectURL(new Blob([response.data]))
      const link = document.createElement('a')
      link.href = url
      link.setAttribute('download', `${book.creator || 'unknown'} - ${book.title || book.id}.epub`)
      document.body.appendChild(link)
      link.click()
      link.remove()
      window.URL.revokeObjectURL(url)
    })
    .catch((err) => console.error(err))
}

watch(
  [() => props.modelValue, () => props.book?.id, foliateViewRef],
  ([open, bookId, view]) => {
    if (open) {
      window.addEventListener('keydown', handleKeydown)
      if (bookId && view) {
        loadBook()
      }
    } else {
      window.removeEventListener('keydown', handleKeydown)
      cleanupBook()
    }
  },
  { flush: 'post' },
)

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeydown)
  cleanupBook()
  detachViewListeners()
})
</script>

<style scoped>
.reader-shell {
  display: flex;
  flex-direction: column;
  height: 100vh;
  width: 100vw;
  overflow: hidden;
  border-radius: 0 !important;
}

.reader-title-wrap {
  min-width: 0;
  max-width: 48vw;
}

.reader-body {
  position: relative;
  display: flex;
  flex: 1 1 0;
  min-height: 0;
  width: 100%;
  overflow: hidden;
}

.reader-toc {
  width: 280px;
  max-width: 80vw;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  background: #f5f5f5;
  color: #212121;
  border-right: 1px solid rgba(0, 0, 0, 0.12);
  z-index: 4;
}

.reader-toc--dark {
  background: #25262b;
  color: #e2e4e9;
  border-right-color: rgba(255, 255, 255, 0.12);
}

@media (max-width: 959px) {
  .reader-toc {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    box-shadow: 2px 0 12px rgba(0, 0, 0, 0.25);
  }
}

.reader-toc-list {
  flex: 1 1 0;
  overflow-y: auto;
  padding: 6px 0;
}

.reader-toc-item {
  display: block;
  width: 100%;
  text-align: left;
  padding: 7px 12px;
  border: 0;
  background: transparent;
  color: inherit;
  font-size: 0.85rem;
  line-height: 1.35;
  cursor: pointer;
  transition: background-color 0.12s ease;
}

.reader-toc-item:hover {
  background: rgba(0, 0, 0, 0.06);
}

.reader-toc--dark .reader-toc-item:hover {
  background: rgba(255, 255, 255, 0.08);
}

.reader-toc-item--active {
  background: rgba(255, 160, 0, 0.18);
  font-weight: 600;
  border-left: 3px solid #ffa000;
}

.reader-stage {
  position: relative;
  flex: 1 1 0;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
}

.foliate-view {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  display: block;
}

.reader-nav-edge {
  position: absolute;
  top: 50%;
  transform: translateY(-50%);
  width: 40px;
  height: 72px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: inherit;
  opacity: 0.35;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 2;
  transition: opacity 0.15s ease, background-color 0.15s ease;
}

.reader-nav-edge:hover {
  opacity: 0.9;
  background: rgba(128, 128, 128, 0.16);
}

.reader-nav-edge--left {
  left: 4px;
}

.reader-nav-edge--right {
  right: 4px;
}

.reader-overlay {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  background: inherit;
  z-index: 3;
}

.reader-footer {
  border-top: 1px solid rgba(0, 0, 0, 0.12);
  background: rgba(0, 0, 0, 0.03);
}

.reader-footer--dark {
  border-top-color: rgba(255, 255, 255, 0.12);
  background: rgba(255, 255, 255, 0.04);
}

.reader-slider {
  flex: 1 1 0;
  min-width: 80px;
  accent-color: #ffa000;
  cursor: pointer;
}

.reader-progress-label {
  white-space: nowrap;
  min-width: 72px;
  text-align: right;
  opacity: 0.78;
}
</style>
