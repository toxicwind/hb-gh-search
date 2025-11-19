import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { SearchCategory, SearchEnvelope, SearchResult } from './types'
import './App.css'

const API_BASE = import.meta.env.VITE_API_BASE ?? 'http://localhost:8877'
const DEFAULT_CATEGORIES: SearchCategory[] = ['repositories', 'code']
const MIN_PER_PAGE = 3
const MAX_PER_PAGE = 20

function App() {
  const [query, setQuery] = useState('')
  const [perPage, setPerPage] = useState(8)
  const [selectedCategories, setSelectedCategories] = useState<Set<SearchCategory>>(
    () => new Set(DEFAULT_CATEGORIES),
  )
  const [results, setResults] = useState<SearchResult[]>([])
  const [summary, setSummary] = useState('')
  const [loadingSearch, setLoadingSearch] = useState(false)
  const [loadingSummary, setLoadingSummary] = useState(false)
  const [errorMessage, setErrorMessage] = useState<string | null>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const isMac = /mac/i.test(navigator.platform)

  useEffect(() => {
    const handler = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        inputRef.current?.focus()
      }
    }
    window.addEventListener('keydown', handler)
    return () => window.removeEventListener('keydown', handler)
  }, [])

  const selectedCategoryList = useMemo(
    () => Array.from(selectedCategories.values()),
    [selectedCategories],
  )

  const groupedResults = useMemo(() => {
    return selectedCategoryList.reduce<Record<SearchCategory, SearchResult[]>>(
      (acc, category) => {
        acc[category] = results.filter((result) => result.category === category)
        return acc
      },
      { repositories: [], code: [] },
    )
  }, [results, selectedCategoryList])

  const toggleCategory = (category: SearchCategory) => {
    setSelectedCategories((prev) => {
      const next = new Set(prev)
      if (next.has(category)) {
        if (next.size === 1) {
          return next
        }
        next.delete(category)
      } else {
        next.add(category)
      }
      return next
    })
  }

  const handleSearch = useCallback(
    async (evt?: React.FormEvent) => {
      evt?.preventDefault()
      const trimmed = query.trim()
      if (!trimmed) {
        setErrorMessage('Enter a query to search GitHub')
        return
      }

      setLoadingSearch(true)
      setErrorMessage(null)
      setSummary('')

      const params = new URLSearchParams({ query: trimmed, per_page: String(perPage) })
      if (selectedCategoryList.length !== DEFAULT_CATEGORIES.length) {
        params.set('categories', selectedCategoryList.join(','))
      }

      try {
        const response = await fetch(`${API_BASE}/search?${params.toString()}`)
        if (!response.ok) {
          throw new Error(`Search failed (${response.status})`)
        }
        const payload: SearchEnvelope = await response.json()
        setResults(payload.results)
        if (!payload.results.length) {
          setSummary('No matches yet — try a different phrase or widen your categories.')
        }
      } catch (error) {
        const message = error instanceof Error ? error.message : 'Search failed'
        setErrorMessage(message)
      } finally {
        setLoadingSearch(false)
      }
    },
    [perPage, query, selectedCategoryList],
  )

  const handleSummarize = useCallback(async () => {
    const trimmed = query.trim()
    if (!trimmed) {
      setErrorMessage('Enter a query first')
      return
    }
    setLoadingSummary(true)
    setErrorMessage(null)
    try {
      const response = await fetch(`${API_BASE}/v1/chat/completions`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          model: 'hb-gh-search-v0',
          messages: [
            {
              role: 'user',
              content: `Search GitHub for "${trimmed}" and explain which repositories or files look most relevant.`,
            },
          ],
          tools: [
            {
              type: 'function',
              function: { name: 'search' },
            },
          ],
        }),
      })
      if (!response.ok) {
        throw new Error(`Chat endpoint responded with ${response.status}`)
      }
      const payload = await response.json()
      const content = payload?.choices?.[0]?.message?.content as string | undefined
      if (content) {
        setSummary(content)
      } else {
        setSummary('The chat endpoint did not return any content.')
      }
    } catch (error) {
      const message = error instanceof Error ? error.message : 'Chat request failed'
      setErrorMessage(message)
    } finally {
      setLoadingSummary(false)
    }
  }, [query])

  const handlePerPageChange = (value: number) => {
    const clamped = Math.min(MAX_PER_PAGE, Math.max(MIN_PER_PAGE, value))
    setPerPage(clamped)
  }

  return (
    <div className="app-shell">
      <header className="app-header">
        <div>
          <p className="eyebrow">hb-gh-search</p>
          <h1>Search like a power user</h1>
          <p className="lede">
            Thin client that fans out to GitHub\'s code + repository search and keeps the query untouched.
            Toggle categories, run the REST endpoints, and ask the OpenAI-style facade for summaries.
          </p>
        </div>
        <div className="shortcut-pill" aria-label="Keyboard shortcut">
          {isMac ? '⌘ K' : 'Ctrl K'} to focus
        </div>
      </header>

      <form className="search-panel" onSubmit={handleSearch}>
        <div className="input-row">
          <input
            ref={inputRef}
            type="text"
            className="search-input"
            placeholder="Type a GitHub search query …"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
          <button className="primary" type="submit" disabled={loadingSearch}>
            {loadingSearch ? 'Searching…' : 'Search'}
          </button>
        </div>
        <div className="control-row">
          <div className="category-toggle">
            {DEFAULT_CATEGORIES.map((category) => {
              const active = selectedCategories.has(category)
              return (
                <button
                  key={category}
                  type="button"
                  className={active ? 'toggle active' : 'toggle'}
                  onClick={() => toggleCategory(category)}
                >
                  {category === 'repositories' ? 'Repositories' : 'Code'}
                </button>
              )
            })}
          </div>
          <label className="per-page">
            <span>Matches per type</span>
            <input
              type="number"
              min={MIN_PER_PAGE}
              max={MAX_PER_PAGE}
              value={perPage}
              onChange={(event) => handlePerPageChange(Number(event.target.value))}
            />
          </label>
          <button
            type="button"
            className="ghost"
            onClick={handleSummarize}
            disabled={loadingSummary || !results.length}
          >
            {loadingSummary ? 'Summarizing…' : 'Ask the /v1/chat facade'}
          </button>
        </div>
      </form>

      {errorMessage && <div className="alert">{errorMessage}</div>}

      <section className="results-section">
        {selectedCategoryList.map((category) => (
          <div key={category} className="category-block">
            <div className="category-header">
              <h2>{category === 'repositories' ? 'Repositories' : 'Code matches'}</h2>
              <span className="count-pill">{groupedResults[category].length}</span>
            </div>
            <ul className="result-list">
              {groupedResults[category].map((result) => (
                <li key={`${result.url}-${result.path ?? ''}`} className="result-card">
                  <div className="result-meta">
                    <a href={result.url} target="_blank" rel="noreferrer">
                      <h3>{result.title}</h3>
                    </a>
                    {result.subtitle && <p className="subtitle">{result.subtitle}</p>}
                    <div className="meta-row">
                      <span>{result.repository}</span>
                      {result.path && <span className="path">{result.path}</span>}
                      {typeof result.stars === 'number' && (
                        <span className="stars">★ {result.stars.toLocaleString()}</span>
                      )}
                      {result.language && <span>{result.language}</span>}
                    </div>
                  </div>
                  {result.snippet && (
                    <p className="snippet">{highlightText(result.snippet, query)}</p>
                  )}
                  {!!result.highlights.length && (
                    <div className="highlights">
                      {result.highlights.slice(0, 3).map((capture) => (
                        <span key={capture}>{capture}</span>
                      ))}
                    </div>
                  )}
                </li>
              ))}
              {!groupedResults[category].length && (
                <li className="empty-card">Nothing in this category yet.</li>
              )}
            </ul>
          </div>
        ))}
      </section>

      <section className="summary-panel">
        <header>
          <div>
            <p className="eyebrow">OpenAI-compatible facade</p>
            <h2>Chat summary</h2>
          </div>
          <button className="ghost" onClick={handleSummarize} disabled={loadingSummary || !results.length}>
            {loadingSummary ? 'Streaming…' : 'Refresh summary'}
          </button>
        </header>
        <div className="summary-body" aria-live="polite">
          {loadingSummary && <p>Waiting for tool output…</p>}
          {!loadingSummary && summary && <pre>{summary}</pre>}
          {!loadingSummary && !summary && <p>Run a search and then ask for a summary to populate this panel.</p>}
        </div>
      </section>
    </div>
  )
}

function highlightText(snippet: string, query: string) {
  const tokens = query
    .split(/\s+/)
    .map((token) => token.trim())
    .filter(Boolean)

  if (!tokens.length) {
    return snippet
  }

  const escaped = tokens.map((token) => token.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
  const regex = new RegExp(`(${escaped.join('|')})`, 'gi')
  const parts = snippet.split(regex)
  return parts.map((part, index) => {
    const isMatch = tokens.some((token) => part.toLowerCase() === token.toLowerCase())
    return isMatch ? <mark key={`${part}-${index}`}>{part}</mark> : <span key={`${part}-${index}`}>{part}</span>
  })
}

export default App
