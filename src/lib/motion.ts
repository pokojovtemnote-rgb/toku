import type { Transition } from "framer-motion";

/** Panel/dock springs: fast, stiff, no visible bounce. */
export const spring: Transition = {
  type: "spring",
  stiffness: 460,
  damping: 38,
  mass: 1,
};

/** Micro-interactions: tighter and quicker than panel motion. */
export const snap: Transition = {
  type: "spring",
  stiffness: 700,
  damping: 40,
  mass: 0.6,
};

/** Short fades for view and message swaps. */
export const fade: Transition = {
  duration: 0.14,
  ease: [0.25, 0.1, 0.25, 1],
};
