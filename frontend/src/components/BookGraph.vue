<template>
  <v-container fluid class="pa-4">
    <v-progress-linear v-if="loading" indeterminate color="indigo-darken-2" class="mb-3" />

    <v-alert v-if="errorMsg" type="error" variant="tonal" class="mb-4">
      {{ errorMsg }}
    </v-alert>

    <template v-if="graph">
      <!-- Top book header & Path Finder controls -->
      <v-card class="mb-4">
        <v-card-text>
          <v-row align="center">
            <v-col cols="auto">
              <img
                :src="host + '/img/' + graph.center.id"
                :alt="graph.center.title || 'Book cover'"
                class="book-cover book-cover--header"
                @error="hideBrokenImg"
              >
            </v-col>
            <v-col>
              <div class="text-h5 font-weight-bold">{{ graph.center.title || 'Untitled' }}</div>
              <div
                v-if="graph.center.creator"
                class="text-subtitle-1 text-grey-darken-2 mb-2"
                style="cursor: pointer"
                @click="searchAuthor(graph.center.creator)"
              >
                {{ graph.center.creator }}
              </div>
              <div class="d-flex flex-wrap ga-1">
                <v-chip
                  v-for="t in graph.tags"
                  :key="t.tag"
                  size="small"
                  color="teal-darken-2"
                  variant="tonal"
                  prepend-icon="mdi-tag-outline"
                  link
                  @click="openAutoTag(t.tag)"
                >
                  {{ t.tag }} ({{ Math.round(t.score * 100) }}%)
                </v-chip>
              </div>
            </v-col>
            <v-col cols="12" md="auto" class="d-flex flex-wrap ga-2">
              <v-btn
                variant="tonal"
                color="indigo-darken-2"
                prepend-icon="mdi-map-marker-path"
                @click="pinPathStart(graph.center)"
              >
                Pin as Path Start
              </v-btn>
              <v-btn
                v-if="pinnedStart && pinnedStart.id !== graph.center.id"
                variant="flat"
                color="indigo-darken-2"
                prepend-icon="mdi-transit-connection-variant"
                :loading="pathLoading"
                @click="findPathFromPinned"
              >
                Path from "{{ shortTitle(pinnedStart.title, 22) }}"
              </v-btn>
              <v-btn
                variant="tonal"
                color="amber-darken-4"
                prepend-icon="mdi-book-open-outline"
                @click="openPreview(graph.center)"
              >
                Preview
              </v-btn>
              <v-btn
                variant="outlined"
                color="amber-darken-4"
                prepend-icon="mdi-download"
                @click="download(graph.center)"
              >
                Download
              </v-btn>
            </v-col>
          </v-row>
        </v-card-text>
      </v-card>

      <!-- Shortest Discovery Path Result -->
      <v-card v-if="pathResult" class="mb-4" variant="outlined" color="indigo-darken-2">
        <v-card-title class="d-flex align-center text-subtitle-1">
          <v-icon class="mr-2">mdi-transit-connection-variant</v-icon>
          <span v-if="pathResult.found">
            Discovery Path ({{ pathResult.hops }} {{ pathResult.hops === 1 ? 'hop' : 'hops' }})
          </span>
          <span v-else>No path found within 5 hops</span>
          <v-spacer />
          <v-btn icon="mdi-close" size="x-small" variant="text" @click="pathResult = null" />
        </v-card-title>
        <v-card-text v-if="pathResult.found" class="d-flex align-center flex-wrap ga-2">
          <template v-for="(node, idx) in pathResult.nodes" :key="node.id">
            <v-chip
              :color="node.id === graph.center.id ? 'amber-darken-3' : 'indigo-darken-2'"
              variant="tonal"
              link
              @click="goToBook(node.id)"
            >
              <strong>{{ shortTitle(node.title, 34) }}</strong>
              <span v-if="node.creator" class="ml-1 text-caption">— {{ node.creator }}</span>
            </v-chip>
            <span
              v-if="pathResult.edges[idx]"
              class="text-caption text-grey-darken-2"
            >
              → {{ formatEdgeReason(pathResult.edges[idx]) }} →
            </span>
          </template>
        </v-card-text>
      </v-card>

      <v-row>
        <!-- Interactive Radial Ego-Graph SVG -->
        <v-col cols="12" lg="7">
          <v-card>
            <v-card-title class="d-flex align-center flex-wrap ga-2">
              <span class="text-subtitle-1 font-weight-bold">Local Book Graph</span>
              <span class="text-caption text-grey-darken-1">(hover for details, click to explore)</span>
              <v-spacer />
              <v-switch
                v-model="excludeSameAuthor"
                label="Exclude same author"
                hide-details
                density="compact"
                color="teal-darken-2"
                @update:model-value="refreshSimilar()"
              />
            </v-card-title>

            <v-card-text class="pa-2">
              <div style="position: relative">
                <svg
                  viewBox="0 0 760 480"
                  style="width: 100%; height: auto; display: block; background: #fafafa; border-radius: 8px"
                >
                  <!-- Edges -->
                  <line
                    v-for="(edge, i) in svgLayout.edges"
                    :key="'e-' + i"
                    :x1="edge.x1"
                    :y1="edge.y1"
                    :x2="edge.x2"
                    :y2="edge.y2"
                    :stroke="hoveredId === edge.targetId ? '#111' : edge.color"
                    :stroke-width="hoveredId === edge.targetId ? 3 : edge.width"
                    :stroke-opacity="hoveredId && hoveredId !== edge.targetId ? 0.25 : 0.7"
                  />

                  <!-- Surrounding Nodes -->
                  <g
                    v-for="node in svgLayout.nodes"
                    :key="node.id"
                    style="cursor: pointer"
                    @mouseenter="hoveredNode = node"
                    @mouseleave="hoveredNode = null"
                    @click="onNodeClick(node)"
                  >
                    <circle
                      :cx="node.x"
                      :cy="node.y"
                      :r="node.r"
                      :fill="node.fill"
                      :stroke="hoveredId === node.id ? '#111' : '#fff'"
                      stroke-width="2"
                    />
                    <text
                      :x="node.x"
                      :y="node.y + node.r + 13"
                      text-anchor="middle"
                      font-size="11"
                      fill="#222"
                      font-weight="500"
                    >
                      {{ node.label }}
                    </text>
                  </g>

                  <!-- Center Book Node -->
                  <g>
                    <circle cx="380" cy="240" r="24" fill="#FFA000" stroke="#424242" stroke-width="2.5" />
                    <text x="380" y="244" text-anchor="middle" font-size="11" font-weight="700" fill="#111">
                      BOOK
                    </text>
                    <text x="380" y="279" text-anchor="middle" font-size="12" font-weight="700" fill="#111">
                      {{ shortTitle(graph.center.title, 30) }}
                    </text>
                  </g>
                </svg>

                <!-- Rich Floating Hover Popup for Graph Nodes -->
                <v-card
                  v-if="hoveredNode && hoveredNode.kind === 'book'"
                  elevation="4"
                  border
                  class="pa-3"
                  :style="popupStyle"
                >
                  <div class="d-flex align-start ga-3">
                    <img
                      :src="host + '/img/' + hoveredNode.book.id"
                      :alt="hoveredNode.book.title || 'Book cover'"
                      class="book-cover book-cover--popup flex-shrink-0"
                      @error="hideBrokenImg"
                    >
                    <div style="min-width: 0; flex: 1">
                      <div class="d-flex align-start justify-space-between ga-1">
                        <div class="text-subtitle-2 font-weight-bold text-black" style="line-height: 1.25">
                          {{ hoveredNode.book.title || 'Untitled' }}
                        </div>
                        <v-chip size="x-small" color="teal-darken-2" variant="flat" class="flex-shrink-0">
                          {{ Math.round(hoveredNode.score * 100) }}%
                        </v-chip>
                      </div>
                      <div v-if="hoveredNode.book.creator" class="text-caption text-grey-darken-2 mt-1">
                        {{ hoveredNode.book.creator }}
                      </div>
                      <div class="text-caption text-grey-darken-1 mt-1">
                        <span v-if="hoveredNode.book.moddate">{{ formatDate(hoveredNode.book.moddate) }}</span>
                        <span v-if="hoveredNode.book.moddate && hoveredNode.book.publisher"> · </span>
                        <span v-if="hoveredNode.book.publisher" class="text-amber-darken-4">
                          {{ hoveredNode.book.publisher }}
                        </span>
                        <span v-if="hoveredNode.book.filesize">
                          · {{ (hoveredNode.book.filesize / 1048576).toFixed(2) }} MB
                        </span>
                      </div>
                      <div v-if="hoveredNode.book.auto_tags?.length" class="d-flex flex-wrap ga-1 mt-2">
                        <v-chip
                          v-for="t in hoveredNode.book.auto_tags"
                          :key="t"
                          size="x-small"
                          color="teal-darken-2"
                          variant="tonal"
                        >
                          {{ t }}
                        </v-chip>
                      </div>
                    </div>
                  </div>

                  <div
                    v-if="plainPreview(hoveredNode.book)"
                    class="text-caption text-grey-darken-3 mt-2"
                    style="line-height: 1.4"
                  >
                    <span v-if="!hasDescription(hoveredNode.book)" class="font-italic text-grey-darken-1">
                      Excerpt:
                    </span>
                    {{ plainPreview(hoveredNode.book, 260) }}
                  </div>

                  <div v-if="hoveredNode.book.subject?.length" class="d-flex flex-wrap ga-1 mt-2">
                    <v-chip
                      v-for="s in hoveredNode.book.subject.slice(0, 4)"
                      :key="s"
                      size="x-small"
                      variant="outlined"
                      color="grey-darken-1"
                    >
                      {{ s }}
                    </v-chip>
                  </div>

                  <div class="text-caption text-indigo-darken-2 mt-2 font-weight-medium">
                    Click node to center graph on this book
                  </div>
                </v-card>

                <v-card
                  v-else-if="hoveredNode"
                  elevation="3"
                  border
                  class="px-3 py-2"
                  :style="compactPopupStyle"
                >
                  <div class="text-subtitle-2 font-weight-bold">
                    {{ hoveredNode.tooltip }}
                  </div>
                  <div class="text-caption text-grey-darken-1">
                    {{ hoveredNode.kind === 'tag' ? 'Click to browse books with this auto-tag' : 'Click to search books by this author' }}
                  </div>
                </v-card>
              </div>

              <div class="mt-2 px-2 d-flex align-center justify-space-between flex-wrap ga-2 text-caption">
                <div class="d-flex ga-3 flex-wrap">
                  <span><span style="color: #FFA000">●</span> Current Book</span>
                  <span><span style="color: #00897B">●</span> Similar Book</span>
                  <span><span style="color: #2E7D32">●</span> Auto-Tag</span>
                  <span><span style="color: #3949AB">●</span> Similar Author</span>
                </div>
              </div>
            </v-card-text>
          </v-card>
        </v-col>

        <!-- Right-hand Discovery Panels -->
        <v-col cols="12" lg="5" class="d-flex flex-column ga-4">
          <!-- Expandable Similar Books List -->
          <v-card>
            <v-card-title class="text-subtitle-1 font-weight-bold d-flex align-center">
              <span>Similar Books ({{ displayedSimilar.length }})</span>
              <v-spacer />
              <span class="text-caption text-grey-darken-1">click to expand</span>
            </v-card-title>

            <div style="max-height: 540px; overflow-y: auto" class="px-2 pb-2">
              <v-expansion-panels variant="accordion">
                <v-expansion-panel
                  v-for="entry in displayedSimilar"
                  :key="entry.book.id"
                >
                  <v-expansion-panel-title class="py-2">
                    <div class="d-flex align-center justify-space-between w-100 pr-2 ga-2">
                      <div style="min-width: 0">
                        <div class="text-body-2 font-weight-bold text-truncate">
                          {{ entry.book.title || 'Untitled' }}
                        </div>
                        <div class="text-caption text-grey-darken-2 text-truncate">
                          {{ entry.book.creator || 'Unknown author' }}
                        </div>
                      </div>
                      <v-chip size="x-small" color="teal-darken-2" variant="tonal" class="flex-shrink-0">
                        {{ Math.round(entry.score * 100) }}%
                      </v-chip>
                    </div>
                  </v-expansion-panel-title>

                  <v-expansion-panel-text>
                    <div class="d-flex align-start ga-3 mb-2">
                      <img
                        :src="host + '/img/' + entry.book.id"
                        :alt="entry.book.title || 'Book cover'"
                        class="book-cover book-cover--row flex-shrink-0"
                        @error="hideBrokenImg"
                      >
                      <div style="min-width: 0; flex: 1">
                        <div class="text-caption text-grey-darken-1 mb-2">
                          <span v-if="entry.book.moddate">
                            Published <b>{{ formatDate(entry.book.moddate) }}</b>
                          </span>
                          <span v-if="entry.book.publisher">
                            by
                            <b
                              class="text-amber-darken-4"
                              style="cursor: pointer"
                              @click="searchPublisher(entry.book.publisher)"
                            >
                              {{ entry.book.publisher }}
                            </b>
                          </span>
                          <span v-if="entry.book.filesize">
                            · {{ (entry.book.filesize / 1048576).toFixed(2) }} MB
                          </span>
                        </div>

                        <div
                          v-if="hasDescription(entry.book)"
                          class="text-body-2 text-black"
                          style="max-height: 180px; overflow-y: auto; line-height: 1.45"
                          v-html="entry.book.description"
                        />
                        <div
                          v-else-if="entry.book.excerpt"
                          class="text-body-2 text-grey-darken-3"
                          style="max-height: 180px; overflow-y: auto; line-height: 1.45"
                        >
                          <div class="text-caption text-grey-darken-1 font-italic mb-1">
                            Opening excerpt (no publisher blurb):
                          </div>
                          {{ plainPreview(entry.book, 420) }}
                        </div>
                        <div v-else class="text-caption text-grey-darken-1 font-italic">
                          No description available.
                        </div>
                      </div>
                    </div>

                    <div v-if="entry.book.auto_tags?.length" class="d-flex flex-wrap ga-1 mb-2">
                      <v-chip
                        v-for="t in entry.book.auto_tags"
                        :key="t"
                        size="x-small"
                        color="teal-darken-2"
                        variant="tonal"
                        prepend-icon="mdi-tag-outline"
                        link
                        @click="openAutoTag(t)"
                      >
                        {{ t }}
                      </v-chip>
                    </div>

                    <div v-if="entry.book.subject?.length" class="d-flex flex-wrap ga-1 mb-2">
                      <v-chip
                        v-for="s in entry.book.subject.slice(0, 6)"
                        :key="s"
                        size="x-small"
                        variant="outlined"
                        color="grey-darken-1"
                        link
                        @click="searchSubject(s)"
                      >
                        {{ s }}
                      </v-chip>
                    </div>

                    <div class="d-flex flex-wrap ga-2 mt-2">
                      <v-btn
                        size="small"
                        variant="tonal"
                        color="indigo-darken-2"
                        prepend-icon="mdi-graph-outline"
                        @click="goToBook(entry.book.id)"
                      >
                        Explore Graph
                      </v-btn>
                      <v-btn
                        size="small"
                        variant="text"
                        color="amber-darken-4"
                        prepend-icon="mdi-book-open-outline"
                        @click="openPreview(entry.book)"
                      >
                        Preview
                      </v-btn>
                      <v-btn
                        size="small"
                        variant="text"
                        color="amber-darken-4"
                        prepend-icon="mdi-download"
                        @click="download(entry.book)"
                      >
                        Download
                      </v-btn>
                      <v-btn
                        size="small"
                        variant="text"
                        color="grey-darken-2"
                        prepend-icon="mdi-map-marker-path"
                        @click="pinPathStart(entry.book)"
                      >
                        Pin Start
                      </v-btn>
                    </div>
                  </v-expansion-panel-text>
                </v-expansion-panel>
              </v-expansion-panels>
            </div>
          </v-card>

          <!-- Related Tags & Similar Authors -->
          <v-card>
            <v-card-title class="text-subtitle-1 font-weight-bold">
              Related Tags & Similar Authors
            </v-card-title>
            <v-card-text>
              <div v-if="graph.related_tags.length" class="mb-3">
                <div class="text-caption text-grey-darken-1 mb-1">Co-occurring auto-tags:</div>
                <div class="d-flex flex-wrap ga-1">
                  <v-chip
                    v-for="rt in graph.related_tags"
                    :key="rt.tag"
                    size="small"
                    color="green-darken-2"
                    variant="tonal"
                    link
                    @click="openAutoTag(rt.tag)"
                  >
                    {{ rt.tag }} ({{ rt.count }})
                  </v-chip>
                </div>
              </div>

              <div v-if="graph.similar_authors.length">
                <div class="text-caption text-grey-darken-1 mb-1">
                  Authors similar to {{ graph.center.creator }}:
                </div>
                <div class="d-flex flex-wrap ga-1">
                  <v-chip
                    v-for="sa in graph.similar_authors"
                    :key="sa.author"
                    size="small"
                    color="indigo-darken-2"
                    variant="tonal"
                    link
                    @click="searchAuthor(sa.author)"
                  >
                    {{ sa.author }} ({{ Math.round(sa.score * 100) }}%)
                  </v-chip>
                </div>
              </div>
            </v-card-text>
          </v-card>
        </v-col>
      </v-row>
    </template>

    <EpubReader v-model="previewDialog" :book="previewBook" />
  </v-container>
</template>

<script>
import { API_HOST } from '../api'
import EpubReader from './EpubReader.vue'

const PINNED_KEY = 'shelfcontrol_path_start'

export default {
  components: { EpubReader },
  props: {
    id: {
      type: [String, Number],
      required: true,
    },
  },
  data() {
    return {
      host: API_HOST,
      loading: false,
      errorMsg: null,
      graph: null,
      displayedSimilar: [],
      excludeSameAuthor: false,
      hoveredNode: null,
      pinnedStart: this.loadPinned(),
      pathLoading: false,
      pathResult: null,
      previewDialog: false,
      previewBook: null,
    }
  },
  computed: {
    hoveredId() {
      return this.hoveredNode?.id || null
    },
    popupStyle() {
      if (!this.hoveredNode) return {}
      const xPct = (this.hoveredNode.x / 760) * 100
      const yPct = (this.hoveredNode.y / 480) * 100
      const onRightHalf = xPct > 50
      const onBottomHalf = yPct > 55

      return {
        position: 'absolute',
        zIndex: 20,
        width: '420px',
        maxWidth: '64%',
        pointerEvents: 'none',
        ...(onRightHalf
          ? { right: `${Math.min(100 - xPct + 3, 36)}%` }
          : { left: `${Math.min(xPct + 3, 36)}%` }),
        ...(onBottomHalf
          ? { bottom: `${Math.max(100 - yPct + 2, 4)}%` }
          : { top: `${Math.max(yPct + 2, 4)}%` }),
      }
    },
    compactPopupStyle() {
      if (!this.hoveredNode) return {}
      const xPct = (this.hoveredNode.x / 760) * 100
      const yPct = (this.hoveredNode.y / 480) * 100
      const onRightHalf = xPct > 50
      const onBottomHalf = yPct > 55

      return {
        position: 'absolute',
        zIndex: 20,
        maxWidth: '280px',
        pointerEvents: 'none',
        ...(onRightHalf
          ? { right: `${100 - xPct + 3}%` }
          : { left: `${xPct + 3}%` }),
        ...(onBottomHalf
          ? { bottom: `${Math.max(100 - yPct + 2, 4)}%` }
          : { top: `${Math.max(yPct + 2, 4)}%` }),
      }
    },
    svgLayout() {
      if (!this.graph) return { nodes: [], edges: [] }
      const cx = 380
      const cy = 240
      const nodes = []
      const edges = []

      // Outer ring: up to 10 similar books
      const books = this.displayedSimilar.slice(0, 10)
      books.forEach((entry, idx) => {
        const angle = -Math.PI / 2 + (idx * 2 * Math.PI) / Math.max(books.length, 1)
        const rx = 285
        const ry = 185
        const x = cx + Math.cos(angle) * rx
        const y = cy + Math.sin(angle) * ry
        const id = `book:${entry.book.id}`
        nodes.push({
          id,
          kind: 'book',
          bookId: entry.book.id,
          book: entry.book,
          score: entry.score,
          x,
          y,
          r: 13 + Math.round(entry.score * 5),
          fill: '#00897B',
          label: this.shortTitle(entry.book.title, 20),
          tooltip: `${entry.book.title || 'Untitled'} — ${entry.book.creator || 'Unknown'} (${Math.round(entry.score * 100)}% similar)`,
        })
        edges.push({
          targetId: id,
          x1: cx,
          y1: cy,
          x2: x,
          y2: y,
          color: '#80CBC4',
          width: 1.2 + entry.score * 2,
        })
      })

      // Inner left-upper arc: fine-grained auto-tags (up to 5)
      const tags = this.graph.tags.slice(0, 5)
      tags.forEach((t, idx) => {
        const angle = -Math.PI * 0.85 + (idx * Math.PI * 0.7) / Math.max(tags.length - 1, 1)
        const x = cx + Math.cos(angle) * 125
        const y = cy + Math.sin(angle) * 95
        const id = `tag:${t.tag}`
        nodes.push({
          id,
          kind: 'tag',
          tag: t.tag,
          x,
          y,
          r: 11,
          fill: '#2E7D32',
          label: t.tag,
          tooltip: `Auto-tag: ${t.tag} (${Math.round(t.score * 100)}%)`,
        })
        edges.push({
          targetId: id,
          x1: cx,
          y1: cy,
          x2: x,
          y2: y,
          color: '#A5D6A7',
          width: 1.5,
        })
      })

      // Inner lower-right arc: top 3 similar authors
      const authors = this.graph.similar_authors.slice(0, 3)
      authors.forEach((a, idx) => {
        const angle = Math.PI * 0.2 + (idx * Math.PI * 0.6) / Math.max(authors.length - 1, 1)
        const x = cx + Math.cos(angle) * 135
        const y = cy + Math.sin(angle) * 95
        const id = `author:${a.author}`
        nodes.push({
          id,
          kind: 'author',
          author: a.author,
          x,
          y,
          r: 11,
          fill: '#3949AB',
          label: this.shortTitle(a.author, 18),
          tooltip: `Similar author: ${a.author} (${Math.round(a.score * 100)}%)`,
        })
        edges.push({
          targetId: id,
          x1: cx,
          y1: cy,
          x2: x,
          y2: y,
          color: '#9FA8DA',
          width: 1.5,
        })
      })

      return { nodes, edges }
    },
  },
  watch: {
    id() {
      this.loadGraph()
    },
  },
  mounted() {
    this.loadGraph()
  },
  methods: {
    hideBrokenImg(event) {
      event.target.style.display = 'none'
    },
    hasDescription(book) {
      return book?.description && book.description.replace(/<[^>]*>/g, '').trim().length > 0
    },
    plainPreview(book, maxLen = 280) {
      const raw = this.hasDescription(book)
        ? book.description.replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim()
        : (book?.excerpt || '').trim()
      if (!raw) return ''
      return raw.length > maxLen ? raw.slice(0, maxLen).trimEnd() + '…' : raw
    },
    formatDate(val) {
      const ts = Date.parse(val)
      return Number.isNaN(ts) ? val : new Date(ts).toLocaleDateString()
    },
    loadPinned() {
      try {
        const raw = sessionStorage.getItem(PINNED_KEY)
        return raw ? JSON.parse(raw) : null
      } catch {
        return null
      }
    },
    pinPathStart(book) {
      if (!book) return
      const payload = { id: book.id, title: book.title || 'Untitled' }
      this.pinnedStart = payload
      try {
        sessionStorage.setItem(PINNED_KEY, JSON.stringify(payload))
      } catch { /* ignore */ }
    },
    findPathFromPinned() {
      if (!this.pinnedStart || !this.graph) return
      this.pathLoading = true
      this.$axios
        .get('/api/graph/path', {
          params: { from: this.pinnedStart.id, to: this.graph.center.id, max_hops: 5 },
        })
        .then((res) => {
          this.pathResult = res.data
        })
        .catch((err) => {
          this.errorMsg = `Path lookup failed: ${err.message}`
        })
        .finally(() => {
          this.pathLoading = false
        })
    },
    formatEdgeReason(edge) {
      if (edge.reason === 'similar_to') {
        return `similar (${Math.round(edge.weight * 100)}%)`
      }
      return edge.reason.replace(':', ': ')
    },
    shortTitle(str, max) {
      if (!str) return 'Untitled'
      return str.length > max ? str.slice(0, max - 1).trimEnd() + '…' : str
    },
    loadGraph() {
      this.loading = true
      this.errorMsg = null
      this.hoveredNode = null
      this.pathResult = null
      this.$axios
        .get(`/api/book/${this.id}/graph`, { params: { limit: 15 } })
        .then((res) => {
          this.graph = res.data
          if (this.excludeSameAuthor) {
            this.refreshSimilar()
          } else {
            this.displayedSimilar = res.data.similar_books || []
          }
        })
        .catch((err) => {
          this.errorMsg = `Could not load book graph: ${err.message}`
        })
        .finally(() => {
          this.loading = false
        })
    },
    refreshSimilar() {
      if (!this.graph) return
      if (!this.excludeSameAuthor) {
        this.displayedSimilar = this.graph.similar_books || []
        return
      }
      this.$axios
        .get(`/api/book/${this.id}/similar`, {
          params: { limit: 15, exclude_same_author: 'true' },
        })
        .then((res) => {
          this.displayedSimilar = res.data.payload || []
        })
        .catch(() => {})
    },
    onNodeClick(node) {
      if (node.kind === 'book') {
        this.goToBook(node.bookId)
      } else if (node.kind === 'tag') {
        this.openAutoTag(node.tag)
      } else if (node.kind === 'author') {
        this.searchAuthor(node.author)
      }
    },
    goToBook(bookId) {
      this.$router.push({ name: 'explore', params: { id: bookId } })
    },
    openAutoTag(tag) {
      this.$router.push({ name: 'books', params: { search: '*' }, query: { autotag: tag } })
    },
    searchAuthor(author) {
      this.$router.push({ name: 'books', params: { search: `creator:"${author}"` } })
    },
    searchPublisher(publisher) {
      this.$router.push({ name: 'books', params: { search: `publisher:"${publisher}"` } })
    },
    searchSubject(tag) {
      this.$router.push({ name: 'books', params: { search: `tags:"/${tag}"` } })
    },
    openPreview(book) {
      this.previewBook = book
      this.previewDialog = true
    },
    download(book) {
      this.$axios
        .get(`/api/book/${book.id}`, {
          responseType: 'arraybuffer',
        })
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
        .catch((error) => console.error(error))
    },
  },
}
</script>

<style scoped>
.book-cover {
  display: block;
  height: auto;
  object-fit: contain;
  align-self: flex-start;
  border-radius: 4px;
  box-shadow: 0 1px 4px rgba(0, 0, 0, 0.18);
}

.book-cover--header {
  width: 104px;
  max-height: 170px;
}

.book-cover--popup {
  width: 108px;
  max-height: 175px;
}

.book-cover--row {
  width: 120px;
  max-height: 195px;
}
</style>
