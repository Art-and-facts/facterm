import { isValidElement, useState, type ReactNode } from 'react'
import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { ArrowRightToLine, Check, Copy } from 'lucide-react'
import { cn } from '@renderer/lib/utils'

interface MarkdownMessageProps {
  content: string
  className?: string
  /** When provided, code blocks get a button that types the snippet at the active terminal's prompt (never auto-submitted). */
  onInsertCommand?: (text: string) => void
}

function extractText(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node)
  if (Array.isArray(node)) return node.map(extractText).join('')
  if (isValidElement<{ children?: ReactNode }>(node)) return extractText(node.props.children)
  return ''
}

function CodeBlock({
  children,
  onInsertCommand
}: {
  children: ReactNode
  onInsertCommand?: (text: string) => void
}): React.JSX.Element {
  const [copied, setCopied] = useState(false)
  const [inserted, setInserted] = useState(false)

  function handleCopy(): void {
    window.api.clipboard.writeText(extractText(children))
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }

  function handleInsert(): void {
    onInsertCommand?.(extractText(children).replace(/\n$/, ''))
    setInserted(true)
    setTimeout(() => setInserted(false), 1500)
  }

  return (
    <div className="group relative">
      <pre className="overflow-x-auto rounded-md border border-border bg-muted p-3 pr-16 font-mono text-xs leading-relaxed">
        {children}
      </pre>
      <div className="absolute right-2 top-2 flex gap-1 opacity-0 transition-opacity group-hover:opacity-100">
        {onInsertCommand && (
          <button
            type="button"
            onClick={handleInsert}
            title={inserted ? 'Sent to terminal' : "Type at the terminal's prompt — you press Enter"}
            className="rounded-md border border-border bg-card p-1 text-muted-foreground hover:text-foreground"
          >
            {inserted ? (
              <Check className="h-3 w-3 text-success" />
            ) : (
              <ArrowRightToLine className="h-3 w-3" />
            )}
          </button>
        )}
        <button
          type="button"
          onClick={handleCopy}
          title={copied ? 'Copied' : 'Copy'}
          className="rounded-md border border-border bg-card p-1 text-muted-foreground hover:text-foreground"
        >
          {copied ? <Check className="h-3 w-3 text-success" /> : <Copy className="h-3 w-3" />}
        </button>
      </div>
    </div>
  )
}

export default function MarkdownMessage({
  content,
  className,
  onInsertCommand
}: MarkdownMessageProps): React.JSX.Element {
  return (
    <div className={cn('space-y-2 text-sm leading-relaxed [&>*:first-child]:mt-0 [&>*:last-child]:mb-0', className)}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          a: ({ href, children }) => (
            <a
              href={href}
              target="_blank"
              rel="noopener noreferrer"
              className="text-primary underline underline-offset-2 hover:opacity-80"
            >
              {children}
            </a>
          ),
          p: ({ children }) => <p className="leading-relaxed">{children}</p>,
          ul: ({ children }) => <ul className="list-disc space-y-1 pl-5">{children}</ul>,
          ol: ({ children }) => <ol className="list-decimal space-y-1 pl-5">{children}</ol>,
          li: ({ children }) => <li>{children}</li>,
          h1: ({ children }) => (
            <h1 className="font-display text-base font-semibold">{children}</h1>
          ),
          h2: ({ children }) => (
            <h2 className="font-display text-sm font-semibold">{children}</h2>
          ),
          h3: ({ children }) => (
            <h3 className="font-display text-sm font-semibold">{children}</h3>
          ),
          strong: ({ children }) => <strong className="font-semibold">{children}</strong>,
          code: ({ className: codeClassName, children }) => {
            const isBlock = /language-/.test(codeClassName || '')
            if (isBlock) {
              return <code className={codeClassName}>{children}</code>
            }
            return (
              <code className="rounded bg-muted px-1 py-0.5 font-mono text-[0.85em]">
                {children}
              </code>
            )
          },
          pre: ({ children }) => (
            <CodeBlock onInsertCommand={onInsertCommand}>{children}</CodeBlock>
          ),
          table: ({ children }) => (
            <div className="overflow-x-auto rounded-md border border-border">
              <table className="w-full text-left text-xs">{children}</table>
            </div>
          ),
          thead: ({ children }) => <thead className="bg-accent text-muted-foreground">{children}</thead>,
          th: ({ children }) => <th className="px-2 py-1.5 font-medium">{children}</th>,
          td: ({ children }) => <td className="border-t border-border px-2 py-1.5">{children}</td>,
          blockquote: ({ children }) => (
            <blockquote className="border-l-2 border-primary/50 pl-3 text-muted-foreground">
              {children}
            </blockquote>
          ),
          hr: () => <hr className="border-border" />
        }}
      >
        {content}
      </ReactMarkdown>
    </div>
  )
}
