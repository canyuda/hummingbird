import { createApp } from 'vue'
import './styles/base.css'
import './styles/studio.css'
import './styles/hardware.css'
import './styles/editorial.css'
import './styles/matrix.css'
import { readThemeCache, applyThemeToDom } from './shared/constants'
import App from './App.vue'

// 挂载前先从 localStorage 预涂主题与自动对比度前景色，避免首屏闪烁
const cached = readThemeCache()
applyThemeToDom(cached.themeId, cached.themeColor)

createApp(App).mount('#app')
