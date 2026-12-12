import { createApp } from 'vue'
import { createWebHistory, createRouter } from 'vue-router'
import epubjs from '@parkdoeui/epubjs'

import { api } from './api'
import vuetify from '@/plugins/vuetify'
import App from './App.vue'
import Books from './components/Books.vue'
import Categories from './components/Categories.vue'
import BookGraph from './components/BookGraph.vue'

const router = createRouter({
  history: createWebHistory(import.meta.env.VITE_BASE_URL),
  routes: [
    { path: '/', redirect: '/books/*' },
    { path: '/books/:search?', name: 'books', component: Books, props: true },
    { path: '/categories/:type?', name: 'categories', component: Categories, props: true },
    { path: '/book/:id/explore', name: 'explore', component: BookGraph, props: true },
  ],
})

const app = createApp(App)
app.config.globalProperties.$axios = api
app.config.globalProperties.$epubjs = epubjs

app.use(router)
app.use(vuetify)

router.isReady().then(() => app.mount('#app'))
