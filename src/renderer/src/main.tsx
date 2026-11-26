import ReactDOM from 'react-dom/client'
import App from './App'

// Latin-subset builds only: the UI never needs Cyrillic/Greek/Vietnamese glyphs.
import '@fontsource/ibm-plex-sans/latin-400.css'
import '@fontsource/ibm-plex-sans/latin-500.css'
import '@fontsource/ibm-plex-sans/latin-600.css'
import '@fontsource/jetbrains-mono/latin-400.css'
import '@fontsource/jetbrains-mono/latin-500.css'
import '@fontsource/jetbrains-mono/latin-700.css'
import './index.css'

ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(<App />)
