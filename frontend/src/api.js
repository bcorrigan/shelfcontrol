import axios from 'axios'

export const API_HOST = `${import.meta.env.VITE_SCHEME}://${window.location.hostname}${import.meta.env.VITE_PORT}`

export const api = axios.create({
  baseURL: API_HOST,
})
