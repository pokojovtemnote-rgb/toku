import { useCallback, useEffect, useRef, useState } from "react";
import {
  motion,
  useMotionValue,
  useReducedMotion,
  useSpring,
} from "framer-motion";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";

export type CompanionState =
  | "idle"
  | "listening"
  | "thinking"
  | "streaming"
  | "tools"
  | "error"
  | "sleeping"
  | "downloading"
  | "vision"
  | "scared"
  | "idle_sleep";

interface TokuCompanionProps {
  state?: CompanionState;
  size?: number;
  tokS?: number;
  /** Download progress 0..1 for the `downloading` state. */
  progress?: number;
  /** Follow the pointer and fall asleep after inactivity. */
  track?: boolean;
  className?: string;
}

const ACCENT = "#8B5CF6";
const OBSIDIAN = "#09090B";
const DANGER = "#DC2626";
const BODY =
  "M 50 8 C 80 8 99 22 99 48 C 99 74 82 92 50 92 C 18 92 1 74 1 48 C 1 22 20 8 50 8 Z";
const SPRING = { type: "spring", stiffness: 420, damping: 32 } as const;
const SLEEP_AFTER_MS = 90_000;

export function TokuCompanion({
  state = "idle",
  size = 34,
  tokS,
  progress = 0,
  track = false,
  className,
}: TokuCompanionProps) {
  const reduced = useReducedMotion();
  const t = useT();
  const buttonRef = useRef<HTMLButtonElement>(null);
  const [hovered, setHovered] = useState(false);
  const [blinking, setBlinking] = useState(false);
  const [winking, setWinking] = useState(false);
  const [asleep, setAsleep] = useState(false);

  const coarse = state === "sleeping" && hovered ? "idle" : state;
  const visual: CompanionState =
    asleep && coarse === "idle" ? "idle_sleep" : coarse;
  const animated = !reduced && visual !== "sleeping";

  const eyeX = useMotionValue(0);
  const eyeY = useMotionValue(0);
  const springX = useSpring(eyeX, SPRING);
  const springY = useSpring(eyeY, SPRING);

  const wake = useCallback(() => {
    setAsleep(false);
  }, []);

  useEffect(() => {
    if (!track || state !== "idle" || reduced) return;
    let timer = window.setTimeout(() => setAsleep(true), SLEEP_AFTER_MS);
    const activity = () => {
      wake();
      window.clearTimeout(timer);
      timer = window.setTimeout(() => setAsleep(true), SLEEP_AFTER_MS);
    };
    window.addEventListener("pointermove", activity, { passive: true });
    window.addEventListener("pointerdown", activity, { passive: true });
    window.addEventListener("keydown", activity);
    window.addEventListener("focusin", activity);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("pointermove", activity);
      window.removeEventListener("pointerdown", activity);
      window.removeEventListener("keydown", activity);
      window.removeEventListener("focusin", activity);
    };
  }, [reduced, state, track, wake]);

  useEffect(() => {
    if (!animated || visual !== "idle") return;
    let alive = true;
    let timer = 0;
    const schedule = () => {
      timer = window.setTimeout(
        () => {
          if (!alive) return;
          setBlinking(true);
          window.setTimeout(() => {
            if (alive) setBlinking(false);
          }, 110);
          schedule();
        },
        3000 + Math.random() * 2000,
      );
    };
    schedule();
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [animated, visual]);

  useEffect(() => {
    const follows = visual === "idle" || visual === "listening";
    if (!track || reduced || !follows) {
      eyeX.set(0);
      eyeY.set(0);
      return;
    }
    const onMove = (event: PointerEvent) => {
      const rect = buttonRef.current?.getBoundingClientRect();
      if (!rect) return;
      const dx = (event.clientX - (rect.left + rect.width / 2)) / (rect.width / 2);
      const dy = (event.clientY - (rect.top + rect.height / 2)) / (rect.height / 2);
      eyeX.set(Math.max(-1, Math.min(1, dx)) * 2.5);
      eyeY.set(Math.max(-1, Math.min(1, dy)) * 2.2);
    };
    window.addEventListener("pointermove", onMove, { passive: true });
    return () => window.removeEventListener("pointermove", onMove);
  }, [eyeX, eyeY, reduced, track, visual]);

  const wink = () => {
    if (!animated) return;
    setWinking(true);
    window.setTimeout(() => setWinking(false), 190);
  };

  const bodyShift =
    visual === "thinking"
      ? { y: 3 }
      : { y: 0 };
  const eyeShift = visual === "listening" ? 5 : visual === "thinking" ? -4 : 0;
  const downloadShift =
    visual === "downloading" ? (Math.max(0, Math.min(1, progress)) * 2 - 1) * 2.5 : 0;
  const rockDuration = Math.min(1.4, Math.max(0.28, 9 / (tokS && tokS > 0 ? tokS : 7)));

  return (
    <motion.button
      ref={buttonRef}
      type="button"
      aria-label={t("chat.companion")}
      data-companion
      data-state={visual}
      onClick={wink}
      onHoverStart={() => setHovered(true)}
      onHoverEnd={() => setHovered(false)}
      whileTap={animated ? { scale: 0.94 } : undefined}
      className={cn(
        "relative flex shrink-0 items-center justify-center",
        className,
      )}
      style={{ width: size, height: size }}
    >
      <motion.svg
        viewBox="0 0 100 100"
        width={size}
        height={size}
        className="block overflow-visible"
        role="img"
        aria-hidden
        animate={
          visual === "streaming" && animated
            ? { rotate: [-1.6, 1.6, -1.6] }
            : visual === "error" && animated
              ? { x: [0, -1.2, 1.2, 0] }
              : {}
        }
        transition={
          visual === "streaming"
            ? { duration: rockDuration, repeat: Infinity, ease: "easeInOut" }
            : { duration: 0.32 }
        }
      >
        <motion.g
          animate={bodyShift}
          transition={SPRING}
          style={{ transformBox: "view-box", transformOrigin: "50px 50px" }}
        >
          <motion.path
            d={BODY}
            fill="#F4F4F5"
            animate={
              animated && (visual === "idle" || visual === "listening")
                ? { scale: [1, 1.013, 1] }
                : { scale: 1 }
            }
            transition={
              animated && (visual === "idle" || visual === "listening")
                ? { duration: 5.5, repeat: Infinity, ease: "easeInOut" }
                : { duration: 0.25 }
            }
            style={{ transformBox: "fill-box", transformOrigin: "center" }}
          />

          <motion.g
            animate={{ x: downloadShift }}
            transition={SPRING}
            style={{ transformBox: "view-box" }}
          >
            <motion.g
              style={{ x: springX, y: springY, transformBox: "view-box" }}
            >
              <motion.g
                animate={{ y: eyeShift }}
                transition={SPRING}
                style={{ transformBox: "view-box" }}
              >
                {visual === "tools" ? (
                  <ToolsFace />
                ) : visual === "error" ? (
                  <ErrorFace />
                ) : visual === "streaming" ? (
                  <StreamingFace />
                ) : visual === "scared" ? (
                  <ScaredFace />
                ) : visual === "idle_sleep" || visual === "sleeping" ? (
                  <SleepFace />
                ) : (
                  <>
                    <motion.rect
                      x={29}
                      y={39}
                      width={10}
                      height={20}
                      rx={5}
                      fill={OBSIDIAN}
                      animate={{ scaleY: blinking ? 0.08 : 1 }}
                      transition={{ duration: 0.09 }}
                      style={{ transformBox: "fill-box", transformOrigin: "center" }}
                    />
                    <motion.g
                      animate={{ scaleY: winking ? 0.08 : 1 }}
                      transition={{ duration: 0.09 }}
                      style={{ transformBox: "fill-box", transformOrigin: "center" }}
                    >
                      <rect
                        x={61}
                        y={39}
                        width={10}
                        height={20}
                        rx={5}
                        fill={OBSIDIAN}
                      />
                    </motion.g>
                    {visual === "vision" ? (
                      <>
                        <circle cx={32.6} cy={44.2} r={1.7} fill={ACCENT} />
                        <circle cx={64.6} cy={44.2} r={1.7} fill={ACCENT} />
                      </>
                    ) : null}
                  </>
                )}
              </motion.g>
            </motion.g>
          </motion.g>

          {visual === "thinking" ? <ThinkingDots /> : null}
          {visual === "streaming" ? <Sparkle /> : null}
        </motion.g>
      </motion.svg>

      {/*
        The accent dot lives outside the SVG so it can never bias the
        mascot's centering: the body above stays centered in the box, and
        the dot is painted absolutely at its original (84, 30) spot.
      */}
      {visual === "idle" || visual === "tools" ? (
        <span
          aria-hidden
          className="pointer-events-none absolute rounded-full"
          style={{
            left: "84%",
            top: "30%",
            width: "8.4%",
            height: "8.4%",
            transform: "translate(-50%, -50%)",
            backgroundColor: ACCENT,
          }}
        />
      ) : null}
    </motion.button>
  );
}

function ToolsFace() {
  return (
    <>
      <rect x={16} y={38} width={68} height={22} rx={11} fill={OBSIDIAN} />
      <rect x={28} y={46} width={21} height={6} rx={3} fill={ACCENT} />
      <rect x={54} y={46} width={15} height={6} rx={3} fill={ACCENT} />
    </>
  );
}

function ErrorFace() {
  return (
    <>
      <path
        d="M28 43 L40 55 M40 43 L28 55 M60 43 L72 55 M72 43 L60 55"
        stroke={DANGER}
        strokeWidth={4.2}
        strokeLinecap="round"
      />
      <path
        d="M43 69 C46 72 48 72 50 69 C52 72 54 72 57 69"
        stroke={DANGER}
        strokeWidth={3.2}
        strokeLinecap="round"
        fill="none"
      />
    </>
  );
}

function StreamingFace() {
  return (
    <>
      <path
        d="M27 53 C31 45 39 45 43 53"
        stroke={OBSIDIAN}
        strokeWidth={4.4}
        strokeLinecap="round"
        fill="none"
      />
      <path
        d="M57 53 C61 45 69 45 73 53"
        stroke={OBSIDIAN}
        strokeWidth={4.4}
        strokeLinecap="round"
        fill="none"
      />
    </>
  );
}

function ScaredFace() {
  return (
    <>
      <circle cx={34} cy={49} r={4.4} fill={OBSIDIAN} />
      <circle cx={66} cy={49} r={4.4} fill={OBSIDIAN} />
      <circle cx={50} cy={69} r={2.6} fill={OBSIDIAN} />
    </>
  );
}

function SleepFace() {
  return (
    <>
      <rect x={27} y={49} width={14} height={2.6} rx={1.3} fill={OBSIDIAN} />
      <rect x={59} y={49} width={14} height={2.6} rx={1.3} fill={OBSIDIAN} />
    </>
  );
}

function ThinkingDots() {
  return (
    <>
      {[38, 50, 62].map((cx, index) => (
        <motion.circle
          key={cx}
          cx={cx}
          cy={3}
          r={2.2}
          fill={ACCENT}
          animate={{ opacity: [0.25, 1, 0.25], y: [0, -1.6, 0] }}
          transition={{
            duration: 1.1,
            repeat: Infinity,
            ease: "easeInOut",
            delay: index * 0.14,
          }}
        />
      ))}
    </>
  );
}

function Sparkle() {
  return (
    <motion.path
      d="M84 10 L85.4 14.6 L90 16 L85.4 17.4 L84 22 L82.6 17.4 L78 16 L82.6 14.6 Z"
      fill={ACCENT}
      animate={{ opacity: [0.55, 1, 0.55], rotate: [0, 10, 0] }}
      transition={{ duration: 1.25, repeat: Infinity, ease: "easeInOut" }}
      style={{ transformBox: "fill-box", transformOrigin: "center" }}
    />
  );
}
