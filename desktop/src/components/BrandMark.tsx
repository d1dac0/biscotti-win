import { useId } from "react";

/**
 * The Biscotti mark: a shield with a microphone cut out of it, filled sage.
 * The macOS app masks its menu-bar artwork; this draws the same shape inline
 * so there is no raster dependency and the fill follows `--sage`.
 */
export function BrandMark({
  height = 16,
  className,
}: {
  height?: number;
  className?: string;
}) {
  const rawId = useId();
  const maskId = `brand-mark-${rawId.replace(/[^a-zA-Z0-9_-]/g, "")}`;
  const width = (height * 16) / 19;

  return (
    <svg
      className={className ? `brand-mark ${className}` : "brand-mark"}
      width={width}
      height={height}
      viewBox="0 0 16 19"
      aria-hidden="true"
      focusable="false"
    >
      <defs>
        <mask
          id={maskId}
          maskUnits="userSpaceOnUse"
          x="0"
          y="0"
          width="16"
          height="19"
        >
          <path
            d="M8 0.9 15 3.5v6.2c0 4.1-2.9 7.2-7 8.4-4.1-1.2-7-4.3-7-8.4V3.5L8 .9Z"
            fill="#fff"
          />
          <rect
            x="6.35"
            y="4.3"
            width="3.3"
            height="5.1"
            rx="1.65"
            fill="#000"
          />
          <path
            d="M5.3 8.9v.5a2.7 2.7 0 0 0 5.4 0v-.5"
            fill="none"
            stroke="#000"
            strokeWidth="1.25"
            strokeLinecap="round"
          />
          <path
            d="M8 12.2v1.7"
            fill="none"
            stroke="#000"
            strokeWidth="1.25"
            strokeLinecap="round"
          />
        </mask>
      </defs>
      <rect
        width="16"
        height="19"
        fill="currentColor"
        mask={`url(#${maskId})`}
      />
    </svg>
  );
}
