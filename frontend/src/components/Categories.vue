<template>
  <v-card class="fill-height pa-2" flat>
    <v-card-title class="d-flex align-center ga-4 flex-wrap">
      <span class="text-h6">{{ heading }}</span>
      <span v-if="count" class="text-body-2 text-grey-darken-1">
        ({{ count.toLocaleString() }} total)
      </span>
      <v-spacer />
      <v-text-field
        v-model="search"
        append-inner-icon="mdi-magnify"
        label="Filter"
        density="compact"
        variant="outlined"
        single-line
        hide-details
        clearable
        style="max-width: 360px"
        @keydown.enter="docountssearchof()"
      />
    </v-card-title>

    <v-progress-linear v-if="loading" indeterminate color="amber-darken-3" />

    <v-card-text>
      <div v-if="!loading && items.length === 0" class="text-body-1 text-grey-darken-1 pa-4">
        No {{ heading.toLowerCase() }} found.
        <span v-if="type === 'auto_tags'">
          Run <code>shelfcontrol tag</code> or <code>shelfcontrol enrich</code> to generate fine-grained auto-tags.
        </span>
      </div>

      <v-chip-group column>
        <v-chip
          v-for="item in items"
          :key="item[pkfield]"
          :color="type === 'auto_tags' ? 'teal-darken-2' : 'amber-darken-4'"
          variant="tonal"
          link
          @click="navigate(item[pkfield])"
        >
          <strong>{{ item[pkfield] }}</strong>&nbsp;<em>({{ item.count.toLocaleString() }})</em>
        </v-chip>
      </v-chip-group>
    </v-card-text>
  </v-card>
</template>

<script>
export default {
  emits: ['categoriesInit'],
  data() {
    return {
      type: null,
      pkfield: null,
      searchfield: null,
      searchprepend: '',
      page: 1,
      count: 0,
      loading: false,
      debounceTimer: null,
      search: '',
      items: [],
    }
  },
  computed: {
    heading() {
      const labels = {
        auto_tags: 'Fine-Grained Auto-Tags',
        authors: 'Authors',
        tags: 'Publisher Tags',
        publishers: 'Publishers',
      }
      return labels[this.type] || 'Categories'
    },
  },
  watch: {
    search() {
      clearTimeout(this.debounceTimer)
      this.debounceTimer = setTimeout(() => {
        this.docountssearchof()
      }, 250)
    },
    $route(to) {
      if (to.name === 'categories') {
        this.init()
      }
    },
  },
  mounted() {
    this.init()
  },
  beforeUnmount() {
    clearTimeout(this.debounceTimer)
  },
  methods: {
    init() {
      this.$emit('categoriesInit')
      this.type = this.$route.params.type
      this.page = 1
      this.search = ''
      switch (this.type) {
        case 'auto_tags':
          this.pkfield = 'tag'
          this.searchfield = 'autotag'
          this.searchprepend = ''
          break
        case 'authors':
          this.pkfield = 'creator'
          this.searchfield = 'creator'
          this.searchprepend = ''
          break
        case 'publishers':
          this.pkfield = 'publisher'
          this.searchfield = 'publisher'
          this.searchprepend = ''
          break
        case 'tags':
          this.pkfield = 'tag'
          this.searchfield = 'tags'
          this.searchprepend = '/'
          break
      }
      this.fetchCounts('', 300)
    },
    docountssearchof() {
      this.fetchCounts(this.search || '', 1000)
    },
    fetchCounts(query, limit) {
      if (!this.type) return
      this.loading = true
      this.$axios
        .get(`/api/counts/${this.type}`, {
          params: {
            query,
            countorder: 'true',
            ascending: 'false',
            limit,
            start: (this.page - 1) * limit,
          },
        })
        .then((response) => {
          this.items = response.data.payload
          this.count = response.data.count
        })
        .catch((err) => console.error(err))
        .finally(() => {
          this.loading = false
        })
    },
    navigate(item) {
      if (this.type === 'auto_tags') {
        this.$router.push({
          name: 'books',
          params: { search: '*' },
          query: { autotag: item },
        })
      } else {
        this.$router.push({
          name: 'books',
          params: { search: `${this.searchfield}:"${this.searchprepend}${item}"` },
        })
      }
    },
  },
}
</script>
