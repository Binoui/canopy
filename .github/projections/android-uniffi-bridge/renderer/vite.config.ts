import {defineConfig} from 'vite'
import {rendererConfig} from '@githubnext/projections-sdk/vite'

export default defineConfig({
  ...rendererConfig({
    view: 'src/view.tsx',
    name: 'android-uniffi-bridge',
    title: 'Android UniFFI bridge',
    handles: [],
    comparisonModes: ['diff', 'side-by-side', 'animated', 'swipe'],
  }),
  esbuild: {jsx: 'automatic'},
})
