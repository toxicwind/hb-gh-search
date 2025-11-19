export type SearchCategory = 'repositories' | 'code'

export interface SearchResult {
  category: SearchCategory
  title: string
  subtitle?: string
  url: string
  repository: string
  path?: string
  stars?: number
  language?: string
  updated_at?: string
  score: number
  score_breakdown: ScoreBreakdown
  snippet?: string
  highlights: string[]
}

export interface ScoreBreakdown {
  base: number
  stars: number
  recency: number
  text_match: number
  fusion: number
}

export interface SearchEnvelope {
  query: string
  categories: SearchCategory[]
  total: number
  results: SearchResult[]
}
