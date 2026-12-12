<template>
  <v-container fluid class="fill-height align-start">
    <v-row>
      <v-col>
        <v-progress-linear v-if="loading" indeterminate color="amber-darken-3" class="mb-2" />

        <!-- Active auto-tag / bridge / similar-authors context strip -->
        <div v-if="activeAutoTag || similarAuthors.length" class="px-4 pb-2 d-flex flex-column ga-2">
          <div v-if="activeAutoTag" class="d-flex align-center flex-wrap ga-2">
            <span class="text-body-2 text-grey-darken-2">Auto-tag filter:</span>
            <v-chip
              color="teal-darken-2"
              variant="flat"
              size="small"
              closable
              @click:close="clearAutoTag()"
            >
              {{ activeAutoTag }}
            </v-chip>
            <template v-if="bridgeTag">
              <span class="text-body-2 text-grey-darken-2">+</span>
              <v-chip
                color="teal-darken-3"
                variant="flat"
                size="small"
                closable
                @click:close="clearBridgeTag()"
              >
                {{ bridgeTag }}
              </v-chip>
            </template>
            <template v-if="relatedTags.length && !bridgeTag">
              <span class="text-caption text-grey-darken-1 ml-2">Bridge with:</span>
              <v-chip
                v-for="rt in relatedTags"
                :key="rt.tag"
                size="x-small"
                color="teal-darken-1"
                variant="tonal"
                link
                @click="bridgeWithTag(rt.tag)"
              >
                + {{ rt.tag }} ({{ rt.count }})
              </v-chip>
            </template>
          </div>

          <div v-if="similarAuthors.length" class="d-flex align-center flex-wrap ga-2">
            <span class="text-caption text-grey-darken-1">Similar authors:</span>
            <v-chip
              v-for="sa in similarAuthors"
              :key="sa.author"
              size="small"
              color="indigo-darken-2"
              variant="tonal"
              link
              @click="clicksearch('creator:&quot;' + sa.author + '&quot;')"
            >
              {{ sa.author }}
              <span class="ml-1 text-caption">({{ Math.round(sa.score * 100) }}%)</span>
            </v-chip>
          </div>
        </div>

        <div v-if="errorMsg" class="pa-4 text-h6">{{ errorMsg }}</div>

        <v-data-iterator :items="books" :items-per-page="pageSize">
          <template #header>
            <v-list-subheader v-if="count" id="resultList" :key="count" inset>
              {{ position + 1 }}-{{ Math.min(position + pageSize, count) }} of
              {{ count.toLocaleString() }} results
              <span v-if="bridgeTag">bridging "{{ activeAutoTag }}" + "{{ bridgeTag }}"</span>
              <span v-else-if="activeAutoTag && (lastquery === '*' || !lastquery)">for auto-tag "{{ activeAutoTag }}"</span>
              <span v-else>for "{{ lastquery }}"</span>
              <v-chip
                v-if="searchMode !== 'lexical' && !activeAutoTag"
                size="x-small"
                variant="tonal"
                color="amber-darken-4"
                class="ml-2"
              >
                {{ searchMode }}<span v-if="rerank"> + rerank</span>
              </v-chip>
            </v-list-subheader>
          </template>

          <template #default="{ items }">
            <v-list-item
              v-for="(book, index) in items"
              :key="book.raw.id"
              :ref="'card-' + index"
            >
              <v-card style="word-break: normal">
                <v-card-title style="word-break: normal">
                  <div :id="String(index)" style="scroll-margin-top: 100px">
                    <h2 class="text-h6 font-weight-bold text-black">
                      {{ book.raw.title || 'Untitled' }}
                    </h2>
                    <span
                      v-if="book.raw.creator"
                      style="cursor: pointer"
                      class="text-subtitle-1 text-grey-darken-2"
                      @click="clicksearch('creator:&quot;' + book.raw.creator + '&quot;')"
                    >
                      {{ book.raw.creator }}
                    </span>
                  </div>
                </v-card-title>

                <v-card-subtitle style="white-space: break-spaces; opacity: 1">
                  <v-row>
                    <v-col cols="3" sm="2">
                      <v-img
                        max-width="180"
                        style="cursor: pointer"
                        :src="host + '/img/' + book.raw.id"
                        @click="openCover(book.raw.id)"
                      />
                    </v-col>
                    <v-col
                      cols="9"
                      sm="10"
                      class="text-black"
                      style="white-space: normal; word-break: break-word"
                    >
                      <span v-if="hasDescription(book.raw)" v-html="book.raw.description" />
                      <div v-else-if="book.raw.excerpt" class="text-grey-darken-3">
                        <div class="text-caption text-grey-darken-1 font-italic mb-1">
                          Opening excerpt (no publisher blurb):
                        </div>
                        {{ truncateExcerpt(book.raw.excerpt) }}
                      </div>
                    </v-col>
                  </v-row>

                  <div class="mt-3 text-caption">
                    Published
                    <span v-if="book.raw.moddate">
                      <b>{{ formatDate(book.raw.moddate) }}</b>
                    </span>
                    <span v-if="book.raw.publisher">
                      by
                      <b
                        style="cursor: pointer"
                        class="text-amber-darken-4"
                        @click="clicksearch('publisher:&quot;' + book.raw.publisher + '&quot;')"
                      >
                        {{ book.raw.publisher }}.&nbsp;
                      </b>
                    </span>
                    <span class="text-black">
                      Size: {{ (book.raw.filesize / 1048576).toFixed(2) }} Mb
                    </span>
                  </div>
                </v-card-subtitle>

                <v-card-actions>
                  <v-row no-gutters>
                    <!-- Fine-grained auto-tags -->
                    <v-col v-if="book.raw.auto_tags?.length" cols="12" class="d-flex flex-wrap ga-1 mb-1 px-2">
                      <v-chip
                        v-for="tag in book.raw.auto_tags"
                        :key="tag"
                        size="small"
                        color="teal-darken-2"
                        variant="tonal"
                        prepend-icon="mdi-tag-outline"
                        link
                        @click="filterByAutoTag(tag)"
                      >
                        {{ tag }}
                      </v-chip>
                    </v-col>

                    <!-- Original publisher subject tags -->
                    <v-col v-if="book.raw.subject?.length" cols="12" class="d-flex flex-wrap px-1">
                      <v-btn
                        v-for="tag in book.raw.subject"
                        :key="tag"
                        size="x-small"
                        rounded
                        density="compact"
                        variant="text"
                        color="grey-darken-1"
                        class="text-lowercase"
                        @click="clicksearch('tags:&quot;/' + tag + '&quot;')"
                      >
                        {{ tag }}
                      </v-btn>
                    </v-col>

                    <!-- Book action buttons -->
                    <v-col cols="12" class="d-flex flex-wrap ga-1 mt-1">
                      <v-tooltip location="bottom">
                        <template #activator="{ props }">
                          <v-btn
                            variant="text"
                            color="black"
                            prepend-icon="mdi-download"
                            v-bind="props"
                            @click="download(book.raw)"
                          >
                            <template #prepend>
                              <v-icon color="amber-darken-3" />
                            </template>
                            Download
                          </v-btn>
                        </template>
                        <span>{{ (book.raw.filesize / 1048576).toFixed(2) }} Mb</span>
                      </v-tooltip>

                      <v-btn
                        variant="text"
                        color="black"
                        prepend-icon="mdi-book-open-outline"
                        @click="openPreview(book.raw)"
                      >
                        <template #prepend>
                          <v-icon color="amber-darken-3" />
                        </template>
                        Preview
                      </v-btn>

                      <v-btn
                        variant="text"
                        color="black"
                        prepend-icon="mdi-vector-link"
                        @click="openSimilar(book.raw)"
                      >
                        <template #prepend>
                          <v-icon color="teal-darken-2" />
                        </template>
                        Similar
                      </v-btn>

                      <v-btn
                        variant="text"
                        color="black"
                        prepend-icon="mdi-graph-outline"
                        @click="$router.push({ name: 'explore', params: { id: book.raw.id } })"
                      >
                        <template #prepend>
                          <v-icon color="indigo-darken-2" />
                        </template>
                        Explore Graph
                      </v-btn>
                    </v-col>
                  </v-row>
                </v-card-actions>
              </v-card>

              <v-divider v-if="index + 1 < items.length" class="my-2" />
            </v-list-item>
          </template>

          <template #footer>
            <v-pagination
              v-if="count > pageSize && !bridgeTag"
              v-model="page"
              :length="Math.ceil(count / pageSize)"
              :total-visible="15"
              @update:model-value="next"
            />
          </template>
        </v-data-iterator>
      </v-col>
    </v-row>

    <!-- Quick Similar Books Dialog -->
    <v-dialog v-model="similarDialog" max-width="960" scrollable>
      <v-card>
        <v-toolbar color="teal-darken-2" density="comfortable">
          <v-toolbar-title class="text-subtitle-1">
            Similar to "{{ similarTarget?.title }}"
          </v-toolbar-title>
          <v-spacer />
          <v-switch
            v-model="excludeSameAuthor"
            label="Exclude same author"
            hide-details
            density="compact"
            color="amber"
            class="mr-3"
            @update:model-value="fetchSimilar()"
          />
          <v-btn icon="mdi-close" @click="similarDialog = false" />
        </v-toolbar>

        <v-progress-linear v-if="similarLoading" indeterminate color="teal-darken-2" />

        <v-card-text style="max-height: 78vh">
          <div v-if="!similarLoading && similarBooks.length === 0" class="pa-4 text-grey-darken-1">
            No similar books found (ensure vectors/graph are built).
          </div>

          <div v-for="(entry, i) in similarBooks" :key="entry.book.id">
            <div class="d-flex align-start ga-4 py-3">
              <img
                :src="host + '/img/' + entry.book.id"
                :alt="entry.book.title || 'Book cover'"
                style="width: 96px; height: auto; max-height: 155px; object-fit: contain; border-radius: 4px; display: block; box-shadow: 0 1px 4px rgba(0, 0, 0, 0.18)"
                class="flex-shrink-0"
                @error="(e) => (e.target.style.display = 'none')"
              >

              <div style="min-width: 0; flex: 1">
                <div class="d-flex align-start justify-space-between ga-2 flex-wrap">
                  <div>
                    <div class="text-subtitle-1 font-weight-bold text-black" style="line-height: 1.3">
                      {{ entry.book.title || 'Untitled' }}
                      <v-chip size="x-small" color="teal-darken-2" variant="tonal" class="ml-2">
                        {{ Math.round(entry.score * 100) }}% match
                      </v-chip>
                    </div>
                    <div class="text-body-2 text-grey-darken-2">
                      <span
                        v-if="entry.book.creator"
                        style="cursor: pointer"
                        @click="similarDialog = false; clicksearch('creator:&quot;' + entry.book.creator + '&quot;')"
                      >
                        {{ entry.book.creator }}
                      </span>
                      <span v-if="entry.book.moddate" class="text-caption text-grey-darken-1 ml-2">
                        · {{ formatDate(entry.book.moddate) }}
                      </span>
                      <span
                        v-if="entry.book.publisher"
                        class="text-caption text-amber-darken-4 ml-1"
                        style="cursor: pointer"
                        @click="similarDialog = false; clicksearch('publisher:&quot;' + entry.book.publisher + '&quot;')"
                      >
                        · {{ entry.book.publisher }}
                      </span>
                      <span v-if="entry.book.filesize" class="text-caption text-grey-darken-1 ml-1">
                        · {{ (entry.book.filesize / 1048576).toFixed(2) }} MB
                      </span>
                    </div>
                  </div>

                  <div class="d-flex ga-1 flex-shrink-0">
                    <v-btn
                      size="small"
                      variant="tonal"
                      color="indigo-darken-2"
                      prepend-icon="mdi-graph-outline"
                      @click="similarDialog = false; $router.push({ name: 'explore', params: { id: entry.book.id } })"
                    >
                      Graph
                    </v-btn>
                    <v-btn
                      size="small"
                      variant="text"
                      icon="mdi-book-open-outline"
                      title="Preview"
                      @click="similarDialog = false; openPreview(entry.book)"
                    />
                    <v-btn
                      size="small"
                      variant="text"
                      icon="mdi-download"
                      title="Download"
                      @click="download(entry.book)"
                    />
                  </div>
                </div>

                <!-- Full Description or Opening Excerpt -->
                <div
                  v-if="hasDescription(entry.book)"
                  class="text-body-2 text-black mt-2"
                  style="white-space: normal; word-break: break-word; line-height: 1.45"
                  v-html="entry.book.description"
                />
                <div
                  v-else-if="entry.book.excerpt"
                  class="text-body-2 text-grey-darken-3 mt-2"
                  style="white-space: normal; word-break: break-word; line-height: 1.45"
                >
                  <div class="text-caption text-grey-darken-1 font-italic mb-1">
                    Opening excerpt (no publisher blurb):
                  </div>
                  {{ truncateExcerpt(entry.book.excerpt) }}
                </div>

                <!-- Auto-tags & Publisher tags -->
                <div v-if="entry.book.auto_tags?.length" class="mt-2 d-flex flex-wrap ga-1">
                  <v-chip
                    v-for="t in entry.book.auto_tags"
                    :key="t"
                    size="x-small"
                    variant="tonal"
                    color="teal-darken-2"
                    prepend-icon="mdi-tag-outline"
                    link
                    @click="similarDialog = false; filterByAutoTag(t)"
                  >
                    {{ t }}
                  </v-chip>
                </div>
                <div v-if="entry.book.subject?.length" class="mt-1 d-flex flex-wrap ga-1">
                  <v-chip
                    v-for="s in entry.book.subject.slice(0, 6)"
                    :key="s"
                    size="x-small"
                    variant="outlined"
                    color="grey-darken-1"
                    link
                    @click="similarDialog = false; clicksearch('tags:&quot;/' + s + '&quot;')"
                  >
                    {{ s }}
                  </v-chip>
                </div>
              </div>
            </div>
            <v-divider v-if="i + 1 < similarBooks.length" />
          </div>
        </v-card-text>

        <v-card-actions>
          <v-spacer />
          <v-btn
            v-if="similarTarget"
            color="indigo-darken-2"
            variant="tonal"
            prepend-icon="mdi-graph-outline"
            @click="similarDialog = false; $router.push({ name: 'explore', params: { id: similarTarget.id } })"
          >
            Open Full Graph Explorer
          </v-btn>
        </v-card-actions>
      </v-card>
    </v-dialog>

    <!-- EPUB Preview Dialog -->
    <v-dialog v-model="previewdialog" fullscreen transition="dialog-bottom-transition">
      <v-card class="d-flex flex-column fill-height">
        <v-toolbar color="primary">
          <v-btn icon="mdi-close" @click="closePreview" />
          <v-toolbar-title>Read book</v-toolbar-title>
          <v-spacer />
        </v-toolbar>
        <div id="reader" style="flex: 1; min-height: 85vh; width: 100%" />
      </v-card>
    </v-dialog>

    <!-- Cover Zoom Dialog -->
    <v-dialog
      id="cdialog"
      v-model="coverdialog"
      max-width="90vw"
      @keydown.esc="coverdialog = false"
    >
      <v-img
        v-if="coverdialog"
        :src="host + '/img/' + coverid"
        style="cursor: pointer"
        max-height="90vh"
        @click="coverdialog = false"
      />
    </v-dialog>
  </v-container>
</template>

<script>
import { Book, Rendition } from '@parkdoeui/epubjs'
import { API_HOST } from '../api'
import { useAppBarHeight } from './useAppBarHeight'

export default {
  emits: ['bookSearch'],
  setup() {
    const { appBarHeight } = useAppBarHeight()
    return { appBarHeight }
  },
  data() {
    return {
      host: API_HOST,
      coverid: 0,
      books: [],
      count: 0,
      page: 1,
      pageSize: Number(import.meta.env.VITE_PAGE_SIZE) || 20,
      position: 0,
      lastquery: null,
      loading: false,
      coverdialog: false,
      previewdialog: false,
      errorMsg: null,
      searchtext: null,
      selectedIndex: 0,
      epub: null,
      rendition: null,
      relatedTags: [],
      similarAuthors: [],
      similarDialog: false,
      similarLoading: false,
      similarTarget: null,
      similarBooks: [],
      excludeSameAuthor: false,
    }
  },
  computed: {
    searchMode() {
      return this.$route.query.mode || 'hybrid'
    },
    rerank() {
      return this.$route.query.rerank === 'true'
    },
    activeAutoTag() {
      return this.$route.query.autotag || null
    },
    bridgeTag() {
      return this.$route.query.with || null
    },
  },
  watch: {
    $route(to) {
      if (to.name !== 'books') return
      this.page = 1
      this.selectedIndex = 0
      this.runRouteQuery()
    },
  },
  mounted() {
    document.addEventListener('keydown', this.handleKeyDown)
    this.runRouteQuery()
  },
  beforeUnmount() {
    document.removeEventListener('keydown', this.handleKeyDown)
    this.destroyEpub()
  },
  methods: {
    hasDescription(book) {
      return book.description && book.description.replace(/<[^>]*>/g, '').trim().length > 0
    },
    truncateExcerpt(text) {
      return text.length > 520 ? text.slice(0, 520).trimEnd() + '…' : text
    },
    formatDate(val) {
      const ts = Date.parse(val)
      return Number.isNaN(ts) ? val : new Date(ts).toLocaleDateString()
    },
    openCover(id) {
      this.coverid = id
      this.coverdialog = true
    },
    openPreview(book) {
      this.previewdialog = true
      this.$nextTick(() => this.readEpub(book))
    },
    closePreview() {
      this.previewdialog = false
      this.destroyEpub()
    },
    destroyEpub() {
      if (this.rendition) {
        try { this.rendition.destroy() } catch { /* ignore */ }
        this.rendition = null
      }
      if (this.epub) {
        try { this.epub.destroy() } catch { /* ignore */ }
        this.epub = null
      }
    },
    runRouteQuery() {
      const raw = this.$route.params.search
      const q = raw && raw.trim() !== '' ? raw.trim() : '*'
      this.searchtext = q
      this.fetchRelatedContext(q)
      this.dosearchof(q)
    },
    fetchRelatedContext(query) {
      this.relatedTags = []
      this.similarAuthors = []

      if (this.activeAutoTag && !this.bridgeTag) {
        this.$axios
          .get('/api/tags/related', { params: { tag: this.activeAutoTag, limit: 10 } })
          .then((res) => {
            this.relatedTags = res.data.related_tags || []
          })
          .catch(() => {})
      }

      const authorMatch = query.match(/^creator:"([^"]+)"$/i)
      if (authorMatch) {
        this.$axios
          .get('/api/authors/similar', { params: { author: authorMatch[1], limit: 10 } })
          .then((res) => {
            this.similarAuthors = res.data.similar_authors || []
          })
          .catch(() => {})
      }
    },
    dosearchof(param) {
      const q = param && param.trim() !== '' ? param : '*'
      this.searchtext = q
      this.errorMsg = null
      this.loading = true
      if (this.selectedIndex === 0) {
        window.scrollTo(0, 0)
      }

      const start = (this.page - 1) * this.pageSize

      // Bridging two fine-grained tags: /api/tags/related?tag=A&with=B
      if (this.activeAutoTag && this.bridgeTag) {
        this.$axios
          .get('/api/tags/related', {
            params: { tag: this.activeAutoTag, with: this.bridgeTag, limit: 50 },
          })
          .then((response) => {
            const sample = response.data.sample_books || []
            this.books = sample.map((s) => s.book)
            this.count = this.books.length
            this.lastquery = q
            this.position = 0
            this.$emit('bookSearch', q)
            this.zeroResult()
          })
          .catch((err) => {
            this.errorMsg = `Bridge search failed: ${err.message}`
          })
          .finally(() => {
            this.loading = false
          })
        return
      }

      // Browsing a single fine-grained auto-tag with no extra query: /api/autotag/{tag}
      if (this.activeAutoTag && q === '*') {
        this.$axios
          .get(`/api/autotag/${encodeURIComponent(this.activeAutoTag)}`, {
            params: { start, limit: this.pageSize },
          })
          .then((response) => {
            this.books = response.data.payload
            this.count = response.data.count
            this.lastquery = '*'
            this.position = response.data.position
            this.$emit('bookSearch', '*')
            this.zeroResult()
            this.gotoIndex()
          })
          .catch((err) => {
            this.errorMsg = `Auto-tag query failed: ${err.message}`
          })
          .finally(() => {
            this.loading = false
          })
        return
      }

      // Standard / semantic / hybrid search (optionally filtered by autotag)
      const params = {
        query: q,
        limit: this.pageSize,
        start,
        mode: this.searchMode,
      }
      if (this.rerank) {
        params.rerank = 'true'
      }
      if (this.activeAutoTag) {
        params.autotag = this.activeAutoTag
      }

      this.$axios
        .get('/api/search', { params })
        .then((response) => {
          this.books = response.data.payload
          this.count = response.data.count
          this.lastquery = response.data.query
          this.position = response.data.position
          this.$emit('bookSearch', response.data.query)
          this.zeroResult()
          this.gotoIndex()
        })
        .catch((err) => {
          this.errorMsg = `Search failed: ${err.message}`
        })
        .finally(() => {
          this.loading = false
        })
    },
    filterByAutoTag(tag) {
      this.$router.push({
        name: 'books',
        params: { search: '*' },
        query: { autotag: tag },
      })
    },
    bridgeWithTag(tag2) {
      this.$router.push({
        name: 'books',
        params: { search: '*' },
        query: { autotag: this.activeAutoTag, with: tag2 },
      })
    },
    clearAutoTag() {
      const q = { ...this.$route.query }
      delete q.autotag
      delete q.with
      this.$router.push({
        name: 'books',
        params: { search: this.searchtext || '*' },
        query: q,
      })
    },
    clearBridgeTag() {
      const q = { ...this.$route.query }
      delete q.with
      this.$router.push({
        name: 'books',
        params: { search: '*' },
        query: q,
      })
    },
    openSimilar(book) {
      this.similarTarget = book
      this.similarDialog = true
      this.fetchSimilar()
    },
    fetchSimilar() {
      if (!this.similarTarget) return
      this.similarLoading = true
      this.$axios
        .get(`/api/book/${this.similarTarget.id}/similar`, {
          params: {
            limit: 20,
            exclude_same_author: this.excludeSameAuthor ? 'true' : 'false',
          },
        })
        .then((res) => {
          this.similarBooks = res.data.payload || []
        })
        .catch(() => {
          this.similarBooks = []
        })
        .finally(() => {
          this.similarLoading = false
        })
    },
    gotoIndex() {
      location.hash = '#' + this.selectedIndex
    },
    clicksearch(param) {
      this.page = 1
      this.selectedIndex = 0
      this.$router.push({ name: 'books', params: { search: param } })
    },
    nextByKey(topage) {
      const maxPage = Math.max(1, Math.ceil(this.count / this.pageSize))
      if (topage < 1 || topage > maxPage) return
      this.selectedIndex = topage > this.page ? 0 : this.pageSize - 1
      this.page = topage
      this.dosearchof(this.lastquery)
    },
    next(topage) {
      this.page = topage
      this.selectedIndex = 0
      this.dosearchof(this.lastquery)
    },
    scrollToCard() {
      const cardRef = this.$refs[`card-${this.selectedIndex}`]
      const target = Array.isArray(cardRef) ? cardRef[0] : cardRef
      if (target?.$el) {
        const cardPosition = target.$el.getBoundingClientRect().top + window.scrollY - this.appBarHeight
        window.scrollTo({ top: cardPosition, behavior: 'smooth' })
      }
    },
    handlePageDown() {
      this.selectedIndex += 1
      if (this.selectedIndex >= this.books.length) {
        this.nextByKey(this.page + 1)
      } else {
        this.scrollToCard()
      }
    },
    handlePageUp() {
      this.selectedIndex -= 1
      if (this.selectedIndex < 0) {
        if (this.page > 1) {
          this.nextByKey(this.page - 1)
        } else {
          this.selectedIndex = 0
        }
      } else {
        this.scrollToCard()
      }
    },
    handleKeyDown(event) {
      if (this.similarDialog || this.previewdialog || this.coverdialog) return
      if (event.key === 'PageDown') {
        event.preventDefault()
        this.handlePageDown()
      } else if (event.key === 'PageUp') {
        event.preventDefault()
        this.handlePageUp()
      }
    },
    zeroResult() {
      if (this.count === 0) {
        this.errorMsg = this.activeAutoTag
          ? `No results for auto-tag "${this.activeAutoTag}"`
          : `No results for "${this.lastquery}"`
      }
    },
    readEpub(book) {
      this.destroyEpub()
      const reader = document.getElementById('reader')
      if (reader) {
        while (reader.firstChild) {
          reader.removeChild(reader.firstChild)
        }
      }

      const epub = new Book(`${this.host}/api/book/${book.id}.epub`, { openAs: 'epub' })
      const rendition = new Rendition(epub, {
        manager: 'continuous',
        flow: 'scrolled',
        width: '100%',
        height: '100%',
      })
      this.epub = epub
      this.rendition = rendition

      rendition.on('rendered', (_e, iframe) => {
        iframe.iframe.contentWindow.focus()
      })

      epub.ready.then(() => {
        const target = document.getElementById('reader')
        if (target && this.rendition === rendition) {
          rendition.attachTo(target)
          rendition.display(1)
        }
      })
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
