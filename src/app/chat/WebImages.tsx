import { useEffect, useState } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { ExternalLink, X } from "lucide-react";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";

type WebImage = {
  dataUrl: string;
  title: string;
  sourceUrl: string;
  domain: string;
};

const DATA_URL = /^data:image\/(?:jpeg|png|webp);base64,[A-Za-z0-9+/=]+$/;

function safeUrl(value: unknown): string | null {
  if (typeof value !== "string") return null;
  try {
    const url = new URL(value);
    return ["http:", "https:"].includes(url.protocol) && !url.username && !url.password
      ? url.href
      : null;
  } catch {
    return null;
  }
}

function parse(result: unknown): WebImage[] {
  if (result === null || typeof result !== "object" || Array.isArray(result)) return [];
  const images = (result as { images?: unknown }).images;
  if (!Array.isArray(images)) return [];
  return images.flatMap((entry) => {
    if (entry === null || typeof entry !== "object") return [];
    const item = entry as Record<string, unknown>;
    const dataUrl = typeof item.dataUrl === "string" && DATA_URL.test(item.dataUrl) ? item.dataUrl : null;
    const sourceUrl = safeUrl(item.sourceUrl);
    if (!dataUrl || !sourceUrl) return [];
    return [
      {
        dataUrl,
        title: typeof item.title === "string" ? item.title : "",
        sourceUrl,
        domain: typeof item.domain === "string" ? item.domain : new URL(sourceUrl).hostname,
      },
    ];
  });
}

export function WebImages({ result }: { result: unknown }) {
  const t = useT();
  const reduced = useReducedMotion();
  const [active, setActive] = useState<number | null>(null);
  const images = parse(result);
  const current = active !== null ? images[active] : null;

  useEffect(() => {
    if (active === null) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setActive(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [active]);

  if (!images.length) return null;

  return (
    <div data-web-images>
      <ul className="grid grid-cols-4 gap-1.5" aria-label={t("chat.searchSources")}>
        {images.map((image, index) => (
          <li key={`${image.dataUrl.slice(20, 48)}-${index}`} className="min-w-0">
            <button
              type="button"
              onClick={() => setActive(index)}
              aria-label={image.title || t("chat.images.open")}
              className="group relative block aspect-[16/10] w-full overflow-hidden rounded border border-line bg-surface-1 focus-visible:outline-2 focus-visible:outline-accent"
            >
              <img
                src={image.dataUrl}
                alt={image.title}
                loading="lazy"
                className={cn(
                  "h-full w-full object-cover",
                  !reduced && "transition-transform duration-300 group-hover:scale-[1.03]",
                )}
              />
              <span className="absolute inset-x-0 bottom-0 truncate bg-gradient-to-t from-black/85 to-transparent px-1.5 pb-1 pt-4 text-left text-[10px] text-white/85 opacity-0 transition-opacity group-hover:opacity-100">
                {image.domain}
              </span>
            </button>
          </li>
        ))}
      </ul>
      {current ? (
        <div
          role="dialog"
          aria-modal="true"
          aria-label={current.title || t("chat.images.open")}
          data-web-lightbox
          className="fixed inset-0 z-[70] flex items-center justify-center bg-black/80 p-6 backdrop-blur-sm"
          onClick={(event) => {
            if (event.target === event.currentTarget) setActive(null);
          }}
        >
          <motion.div
            initial={reduced ? false : { opacity: 0, scale: 0.97 }}
            animate={{ opacity: 1, scale: 1 }}
            transition={{ duration: reduced ? 0 : 0.18, ease: [0.22, 1, 0.36, 1] }}
            className="flex max-h-full w-full max-w-4xl flex-col overflow-hidden rounded-lg border border-line bg-surface-1"
          >
            <img
              src={current.dataUrl}
              alt={current.title}
              className="max-h-[70vh] w-full bg-black object-contain"
            />
            <div className="flex items-center gap-3 px-4 py-3">
              <div className="min-w-0 flex-1">
                <p className="truncate text-[12px] text-ink">{current.title || current.domain}</p>
                <p className="truncate text-[11px] text-ink-3">{current.domain}</p>
              </div>
              <a
                href={current.sourceUrl}
                target="_blank"
                rel="noopener noreferrer"
                className="flex min-h-7 shrink-0 items-center gap-1.5 rounded border border-line px-2.5 text-[11px] text-ink-2 hover:border-accent/50 hover:text-ink"
              >
                <ExternalLink size={12} aria-hidden />
                {t("chat.images.source")}
              </a>
              <button
                type="button"
                onClick={() => setActive(null)}
                aria-label={t("chat.images.close")}
                className="flex h-7 w-7 shrink-0 items-center justify-center rounded border border-line text-ink-2 hover:border-accent/50 hover:text-ink"
              >
                <X size={14} aria-hidden />
              </button>
            </div>
          </motion.div>
        </div>
      ) : null}
    </div>
  );
}
