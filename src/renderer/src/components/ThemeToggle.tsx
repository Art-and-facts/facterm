import { useEffect, useState } from 'react'
import { Moon, Sun } from 'lucide-react'
import { Button } from '@renderer/components/ui/button'

type Theme = 'light' | 'dark'

const STORAGE_KEY = 'netpet-theme'

function systemTheme(): Theme {
  return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark'
}

function currentTheme(): Theme {
  const stored = localStorage.getItem(STORAGE_KEY)
  return stored === 'light' || stored === 'dark' ? stored : systemTheme()
}

export default function ThemeToggle(): React.JSX.Element {
  const [theme, setTheme] = useState<Theme>(currentTheme)

  useEffect(() => {
    const media = window.matchMedia('(prefers-color-scheme: light)')
    const handleSystemChange = (): void => {
      if (!localStorage.getItem(STORAGE_KEY)) setTheme(systemTheme())
    }
    media.addEventListener('change', handleSystemChange)
    return () => media.removeEventListener('change', handleSystemChange)
  }, [])

  useEffect(() => {
    if (localStorage.getItem(STORAGE_KEY)) {
      document.documentElement.setAttribute('data-theme', theme)
    }
  }, [theme])

  function toggle(): void {
    const next: Theme = theme === 'light' ? 'dark' : 'light'
    localStorage.setItem(STORAGE_KEY, next)
    document.documentElement.setAttribute('data-theme', next)
    setTheme(next)
  }

  return (
    <Button
      size="icon"
      variant="ghost"
      className="h-7 w-7"
      onClick={toggle}
      title={theme === 'light' ? 'Switch to dark mode' : 'Switch to light mode'}
    >
      {theme === 'light' ? <Moon className="h-3.5 w-3.5" /> : <Sun className="h-3.5 w-3.5" />}
    </Button>
  )
}
