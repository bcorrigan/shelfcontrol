<template>
  <v-app id="shelfcontrol">
    <v-app-bar ref="appBar" color="amber">
      <v-app-bar-nav-icon @click="drawer = !drawer" />
      <span
        class="text-h5 ml-2 mr-4"
        style="cursor: pointer; white-space: nowrap"
        @click="$router.push('/books/*')"
      >
        Shelf&nbsp;<span class="font-weight-light">Control</span>
      </span>

      <v-text-field
        id="searchField"
        v-model="searchtext"
        hide-details
        clearable
        density="compact"
        variant="solo"
        bg-color="grey-darken-3"
        placeholder="Search titles, authors, or describe a book..."
        prepend-inner-icon="mdi-magnify"
        class="mr-3"
        style="max-width: 620px"
        @keydown.enter="dosearch()"
        @click:clear="clearAndSearch()"
      />

      <v-btn-toggle
        v-model="searchMode"
        mandatory
        density="compact"
        variant="outlined"
        color="grey-darken-4"
        class="mr-2 d-none d-md-flex"
        @update:model-value="onModeChange"
      >
        <v-btn value="hybrid" size="small">Hybrid</v-btn>
        <v-btn value="semantic" size="small">Semantic</v-btn>
        <v-btn value="lexical" size="small">Lexical</v-btn>
      </v-btn-toggle>

      <v-tooltip location="bottom">
        <template #activator="{ props }">
          <v-btn
            v-bind="props"
            size="small"
            :variant="rerank ? 'flat' : 'outlined'"
            :color="rerank ? 'grey-darken-4' : 'grey-darken-3'"
            prepend-icon="mdi-auto-fix"
            class="mr-2 d-none d-lg-flex"
            @click="toggleRerank"
          >
            Rerank
          </v-btn>
        </template>
        <span>Cross-encoder reranking for higher natural-language precision (slightly slower)</span>
      </v-tooltip>

      <v-spacer />
    </v-app-bar>

    <v-navigation-drawer v-model="drawer" color="grey-lighten-2">
      <v-list density="compact" nav class="mt-2">
        <template v-for="(item, i) in items" :key="i">
          <v-divider v-if="item.divider" class="my-3" />
          <v-list-item
            v-else
            :to="item.route"
            :prepend-icon="item.icon"
            :title="item.text"
          />
        </template>
      </v-list>
    </v-navigation-drawer>

    <v-main>
      <router-view
        @book-search="setSearchField"
        @categories-init="clearSearchField"
      />
    </v-main>
  </v-app>
</template>

<script>
import { useAppBarHeight } from './components/useAppBarHeight'

export default {
  setup() {
    const { setAppBarHeight } = useAppBarHeight()
    return { setAppBarHeight }
  },
  data: () => ({
    searchtext: '*',
    searchMode: 'hybrid',
    rerank: false,
    drawer: null,
    items: [
      { icon: 'mdi-book', text: 'All Books', route: '/books/*' },
      { divider: true },
      { icon: 'mdi-tag-multiple', text: 'Auto-Tags', route: '/categories/auto_tags' },
      { icon: 'mdi-face-man', text: 'Authors', route: '/categories/authors' },
      { icon: 'mdi-tag-outline', text: 'Publisher Tags', route: '/categories/tags' },
      { icon: 'mdi-domain', text: 'Publishers', route: '/categories/publishers' },
    ],
  }),
  watch: {
    $route(to) {
      this.syncFromRoute(to)
    },
  },
  mounted() {
    if (this.$refs.appBar?.$el) {
      this.setAppBarHeight(this.$refs.appBar.$el.offsetHeight)
    }
    this.syncFromRoute(this.$route)
  },
  methods: {
    syncFromRoute(route) {
      if (route.query.mode && ['hybrid', 'semantic', 'lexical'].includes(route.query.mode)) {
        this.searchMode = route.query.mode
      }
      this.rerank = route.query.rerank === 'true'
      if (route.name === 'books') {
        const loadParams = route.params.search
        this.searchtext = loadParams && loadParams.trim() !== '' ? loadParams : '*'
      }
    },
    buildQuery(extra = {}) {
      const q = {}
      if (this.searchMode && this.searchMode !== 'hybrid') {
        q.mode = this.searchMode
      }
      if (this.rerank) {
        q.rerank = 'true'
      }
      if (this.$route.name === 'books' && this.$route.query.autotag) {
        q.autotag = this.$route.query.autotag
      }
      return { ...q, ...extra }
    },
    dosearch() {
      const q = this.searchtext && this.searchtext.trim() !== '' ? this.searchtext.trim() : '*'
      this.searchtext = q
      this.$router.push({
        name: 'books',
        params: { search: q },
        query: this.buildQuery(),
      })
    },
    clearAndSearch() {
      this.searchtext = '*'
      this.$router.push({
        name: 'books',
        params: { search: '*' },
        query: this.buildQuery({ autotag: undefined, with: undefined }),
      })
    },
    onModeChange() {
      if (this.$route.name === 'books') {
        this.dosearch()
      }
    },
    toggleRerank() {
      this.rerank = !this.rerank
      if (this.$route.name === 'books') {
        this.dosearch()
      }
    },
    setSearchField(term) {
      this.searchtext = term
    },
    clearSearchField() {
      this.searchtext = ''
    },
  },
}
</script>
