import { useRef, useState } from "react";
import { Check, Copy } from "lucide-react";
import ReactMarkdown, { type Components } from "react-markdown";
import rehypeHighlight from "rehype-highlight";
import remarkGfm from "remark-gfm";
import "highlight.js/styles/github-dark.css";
import { useT } from "@/i18n";

function CodeBlock({
  className,
  children,
}: {
  className?: string;
  children?: React.ReactNode;
}) {
  const ref = useRef<HTMLElement>(null);
  const [copied, setCopied] = useState(false);
  const t = useT();
  const language = className?.replace("language-", "") || "code";

  const copy = async () => {
    const text = ref.current?.innerText ?? "";
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch {
      setCopied(false);
    }
  };

  return (
    <div className="my-2.5 overflow-hidden rounded-md border border-line bg-[#0A0A0D]">
      <div className="flex h-7 items-center justify-between border-b border-line px-2.5">
        <span className="font-mono text-[10px] lowercase text-ink-3">{language}</span>
        <button
          type="button"
          onClick={copy}
          aria-label={copied ? t("common.copied") : t("chat.copyCode")}
          className="flex items-center gap-1 text-[10px] text-ink-3 transition-colors hover:text-ink"
        >
          {copied ? <Check size={11} /> : <Copy size={11} />}
          {copied ? t("common.copied") : t("common.copy")}
        </button>
      </div>
      <pre className="max-h-[520px] overflow-auto p-3 text-[11.5px] leading-[1.6]">
        <code ref={ref} className={className}>
          {children}
        </code>
      </pre>
    </div>
  );
}

const components: Components = {
  pre: ({ children }) => <>{children}</>,
  code: ({ className, children, ...props }) => {
    if (className?.startsWith("language-")) {
      return <CodeBlock className={className}>{children}</CodeBlock>;
    }
    return (
      <code
        className="rounded bg-surface-3 px-1 py-0.5 font-mono text-[11.5px] text-ink"
        {...props}
      >
        {children}
      </code>
    );
  },
  p: ({ children }) => <p className="my-2 leading-[1.7] first:mt-0 last:mb-0">{children}</p>,
  ul: ({ children }) => <ul className="my-2 list-disc space-y-0.5 pl-5">{children}</ul>,
  ol: ({ children }) => <ol className="my-2 list-decimal space-y-0.5 pl-5">{children}</ol>,
  li: ({ children }) => <li className="pl-0.5">{children}</li>,
  h1: ({ children }) => (
    <h1 className="mb-2 mt-4 text-[17px] font-medium tracking-[-0.015em] text-ink first:mt-0">
      {children}
    </h1>
  ),
  h2: ({ children }) => (
    <h2 className="mb-1.5 mt-4 text-[15px] font-medium tracking-[-0.01em] text-ink first:mt-0">
      {children}
    </h2>
  ),
  h3: ({ children }) => (
    <h3 className="mb-1 mt-3 text-[13.5px] font-medium text-ink first:mt-0">{children}</h3>
  ),
  a: ({ href, children }) => (
    <a
      href={href}
      target="_blank"
      rel="noreferrer"
      className="text-accent-hover underline decoration-line-strong underline-offset-2 hover:text-ink"
    >
      {children}
    </a>
  ),
  blockquote: ({ children }) => (
    <blockquote className="my-2 border-l-2 border-line-strong pl-3 text-ink-2">
      {children}
    </blockquote>
  ),
  hr: () => <hr className="my-4 border-line" />,
  table: ({ children }) => (
    <div className="my-2 overflow-x-auto rounded border border-line">
      <table className="w-full border-collapse text-[12px]">{children}</table>
    </div>
  ),
  th: ({ children }) => (
    <th className="border-b border-line bg-surface-2 px-2 py-1 text-left font-medium text-ink">
      {children}
    </th>
  ),
  td: ({ children }) => <td className="border-b border-line px-2 py-1 text-ink-2">{children}</td>,
  strong: ({ children }) => <strong className="font-medium text-ink">{children}</strong>,
};

export function Markdown({ content }: { content: string }) {
  return (
    <div className="min-w-0 text-[13px] text-ink-2">
      <ReactMarkdown
        remarkPlugins={[[remarkGfm, { singleTilde: false }]]}
        rehypePlugins={[rehypeHighlight]}
        components={components}
      >
        {content}
      </ReactMarkdown>
    </div>
  );
}
