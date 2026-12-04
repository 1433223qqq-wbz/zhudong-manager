import { cn } from "@/lib/utils";

interface ZhudongBrandLogoProps {
  size?: number;
  showWordmark?: boolean;
  subtitle?: string;
  className?: string;
}

/**
 * 诛冬AI管家轨道徽标（源自官网 shu-logo.svg）+ 品牌字标
 */
export function ZhudongBrandLogo({
  size = 28,
  showWordmark = true,
  subtitle = "ZHUDONG",
  className,
}: ZhudongBrandLogoProps) {
  return (
    <span
      className={cn("inline-flex items-center gap-2.5 select-none", className)}
    >
      <svg
        xmlns="http://www.w3.org/2000/svg"
        viewBox="0 0 32 32"
        width={size}
        height={size}
        aria-hidden="true"
        className="shrink-0"
      >
        <circle cx="16" cy="16" r="3.2" fill="var(--zd-brand, #b45309)" />
        <circle
          cx="16"
          cy="16"
          r="9"
          fill="none"
          stroke="var(--zd-brand, #b45309)"
          strokeWidth="1.2"
          strokeOpacity="0.55"
        />
        <circle
          cx="16"
          cy="16"
          r="14.5"
          fill="none"
          stroke="var(--zd-brand, #b45309)"
          strokeWidth="1.1"
          strokeOpacity="0.25"
        />
        <circle cx="25" cy="16" r="1.75" fill="var(--zd-brand, #b45309)" />
      </svg>
      {showWordmark && (
        <span className="flex min-w-0 flex-col leading-none">
          <span className="truncate text-[14px] font-semibold tracking-tight text-fg-1">
            诛冬AI管家
          </span>
          {subtitle && (
            <span className="mt-0.5 truncate font-mono text-[10px] font-medium tracking-[0.14em] text-action-text">
              {subtitle}
            </span>
          )}
        </span>
      )}
    </span>
  );
}
