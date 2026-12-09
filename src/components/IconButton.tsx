import { forwardRef } from "react";
import { motion } from "framer-motion";
import { cn } from "@/lib/cn";
import { snap } from "@/lib/motion";

interface IconButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  label: string;
  active?: boolean;
}

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(
  function IconButton({ label, active, className, children, ...rest }, ref) {
    return (
      <motion.button
        ref={ref}
        type="button"
        aria-label={label}
        title={label}
        whileTap={{ scale: 0.98 }}
        transition={snap}
        className={cn(
          "grid h-7 w-7 shrink-0 place-items-center rounded-md text-ink-3 transition-colors",
          "hover:bg-surface-3 hover:text-ink-2",
          active && "bg-surface-3 text-ink",
          className,
        )}
        {...(rest as React.ComponentProps<typeof motion.button>)}
      >
        {children}
      </motion.button>
    );
  },
);
