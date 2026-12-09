import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { useT } from "@/i18n";

const WORD = ["T", "o", "k", "u"];
const BODY = { width: 108, height: 108 };
const EYES = { width: 11, height: 21, gap: 24 };
const ACCENT_DOT = { size: 9, top: 28, right: 13 };
const LETTER_SPRING = { type: "spring", stiffness: 280, damping: 18, mass: 0.9 } as const;
const BODY_SPRING = { ...LETTER_SPRING, stiffness: 250, damping: 27, mass: 1 };
const EYE_SPRING = { ...LETTER_SPRING, stiffness: 360, damping: 24, mass: 0.8 };

function pacedSpring(
  spring: { type: "spring"; stiffness: number; damping: number; mass: number },
  pace: number,
) {
  // Stretch the spring in time without changing its overshoot.
  return { ...spring, damping: spring.damping * pace, mass: spring.mass * pace ** 2 };
}

export function TokuIntro({ onDone }: { onDone: () => void }) {
  const reduced = useReducedMotion();
  const t = useT();
  const pace =
    import.meta.env.DEV && sessionStorage.getItem("toku.intro.slow") === "1" ? 8 : 1;
  const [phase, setPhase] = useState<"letters" | "morph" | "hello">("letters");
  const [faceVisible, setFaceVisible] = useState(false);
  const [dot, setDot] = useState({ x: 0, y: 0, size: 0 });
  const sceneRef = useRef<HTMLDivElement>(null);
  const wordRef = useRef<HTMLDivElement>(null);
  const anchorRef = useRef<HTMLSpanElement>(null);
  const finished = useRef(false);
  const stage = reduced ? "hello" : phase;
  const expanded = stage !== "letters";

  const finish = useCallback(() => {
    if (finished.current) return;
    finished.current = true;
    onDone();
  }, [onDone]);

  useLayoutEffect(() => {
    if (reduced) return;
    const scene = sceneRef.current;
    const word = wordRef.current;
    const anchor = anchorRef.current;
    if (!scene || !word || !anchor) return;

    const measure = () => {
      const sceneRect = scene.getBoundingClientRect();
      // The scene sits inside the app-wide uiScale transform, so client rects
      // are in screen pixels while framer-motion animates in local pixels.
      // Convert the offset (and the dot size) back to local space, otherwise
      // the head lands off-center at any UI scale other than 1.
      const scaleX = scene.offsetWidth ? sceneRect.width / scene.offsetWidth : 1;
      const scaleY = scene.offsetHeight ? sceneRect.height / scene.offsetHeight : 1;
      const dotRect = anchor.getBoundingClientRect();
      setDot({
        x:
          (sceneRect.left + sceneRect.width / 2 - (dotRect.left + dotRect.width / 2)) /
          scaleX,
        y:
          (sceneRect.top + sceneRect.height / 2 - (dotRect.top + dotRect.height / 2)) /
          scaleY,
        size: dotRect.width / scaleX,
      });
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(scene);
    observer.observe(word);
    return () => observer.disconnect();
  }, [reduced]);

  useEffect(() => {
    if (reduced) return;

    const timers = [
      window.setTimeout(() => setPhase("morph"), 1040 * pace),
      window.setTimeout(() => setFaceVisible(true), 1540 * pace),
      window.setTimeout(() => setPhase("hello"), 1940 * pace),
    ];
    return () => timers.forEach((timer) => window.clearTimeout(timer));
  }, [pace, reduced]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        finish();
        return;
      }
      if (event.key === " " || event.code === "Space" || event.key === "Enter") {
        if (stage === "hello" || event.key !== "Enter") {
          event.preventDefault();
          finish();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [finish, stage]);

  const letterSpring = pacedSpring(LETTER_SPRING, pace);
  const bodySpring = pacedSpring(BODY_SPRING, pace);

  return (
    <div
      ref={sceneRef}
      className="fixed inset-0 z-[60] grid cursor-pointer select-none place-items-center overflow-hidden bg-canvas"
      data-intro
      data-stage={stage}
      onClick={stage === "hello" ? undefined : finish}
    >
      <div
        ref={wordRef}
        aria-label={expanded ? undefined : "Toku."}
        className="flex items-baseline text-[clamp(96px,19vw,220px)] leading-none font-semibold tracking-[-0.04em] text-white"
      >
        {WORD.map((letter, index) => (
          <motion.span
            key={letter}
            aria-hidden
            initial={reduced ? false : { opacity: 0, y: -84, filter: "blur(0px)" }}
            animate={
              expanded
                ? { opacity: 0, y: 22, filter: "blur(8px)" }
                : { opacity: 1, y: 0, filter: "blur(0px)" }
            }
            transition={
              expanded
                ? { duration: reduced ? 0 : 0.3 * pace, ease: "easeInOut" }
                : {
                    y: { ...letterSpring, delay: index * 0.09 * pace },
                    opacity: { duration: 0.14 * pace, delay: index * 0.09 * pace },
                  }
            }
          >
            {letter}
          </motion.span>
        ))}
        <span aria-hidden>
          <span ref={anchorRef} className="relative inline-block h-[0.135em] w-[0.135em]">
            <motion.span
              className={`${reduced ? "fixed top-1/2 left-1/2" : "absolute top-1/2 left-1/2"} block rounded-[54px]`}
              style={{ translate: "-50% -50%" }}
              initial={reduced ? false : { opacity: 0, x: 0, y: -84 }}
              animate={{
                opacity: 1,
                x: expanded && !reduced ? dot.x : 0,
                y: expanded && !reduced ? dot.y : 0,
                width: expanded ? BODY.width : dot.size,
                height: expanded ? BODY.height : dot.size,
                backgroundColor: expanded ? "#F4F4F5" : "#8B5CF6",
              }}
              transition={
                reduced
                  ? { duration: 0 }
                  : expanded
                    ? {
                        ...bodySpring,
                        backgroundColor: { duration: 0.42 * pace, ease: "easeInOut" },
                      }
                    : {
                        duration: 0,
                        y: { ...letterSpring, delay: 0.36 * pace },
                        opacity: { duration: 0.14 * pace, delay: 0.36 * pace },
                      }
              }
            >
              {faceVisible || reduced ? (
                <span data-companion aria-hidden className="absolute inset-0">
                  <motion.span
                    className="absolute inset-0 flex items-center justify-center"
                    initial={reduced ? false : { scaleY: 0.08 }}
                    animate={{ scaleY: 1 }}
                    transition={pacedSpring(EYE_SPRING, pace)}
                  >
                    <motion.span
                      className="flex"
                      style={{ gap: EYES.gap }}
                      initial={reduced ? false : { scaleY: 1 }}
                      animate={reduced ? { scaleY: 1 } : { scaleY: [1, 0.08, 1] }}
                      transition={{ delay: 0.23 * pace, duration: 0.15 * pace, ease: "easeInOut" }}
                    >
                      <span
                        className="rounded-full bg-canvas"
                        style={{ width: EYES.width, height: EYES.height }}
                      />
                      <span
                        className="rounded-full bg-canvas"
                        style={{ width: EYES.width, height: EYES.height }}
                      />
                    </motion.span>
                  </motion.span>
                  <motion.span
                    className="absolute rounded-full bg-accent-hover"
                    style={{
                      width: ACCENT_DOT.size,
                      height: ACCENT_DOT.size,
                      top: ACCENT_DOT.top,
                      right: ACCENT_DOT.right,
                    }}
                    initial={reduced ? false : { opacity: 0, scale: 0.5 }}
                    animate={{ opacity: 1, scale: 1 }}
                    transition={{ ...pacedSpring(EYE_SPRING, pace), delay: 0.12 * pace }}
                  />
                </span>
              ) : null}
            </motion.span>
          </span>
        </span>
      </div>

      {stage === "hello" ? (
        <motion.div
          initial={reduced ? false : { opacity: 0, y: 8 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.24 * pace, ease: "easeOut" }}
          className="absolute inset-x-0 top-[calc(50%+74px)] flex flex-col items-center text-center"
        >
          <div className="text-[19px] font-medium tracking-[-0.02em] text-ink">
            {t("onboarding.introHello")}
          </div>
          <button
            type="button"
            onClick={finish}
            className="mt-4 h-8 rounded-md border border-line-strong px-3.5 text-[12px] text-ink-2 transition-colors hover:bg-surface-2 hover:text-ink"
          >
            {t("onboarding.start")}
          </button>
        </motion.div>
      ) : null}

      <div className="absolute bottom-6 text-[10.5px] text-ink-3">
        {stage === "hello" ? t("onboarding.enterToStart") : t("onboarding.clickToSkip")}
      </div>
    </div>
  );
}
