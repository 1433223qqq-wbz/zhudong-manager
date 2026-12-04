import { HoverTip } from "@/components/ui/hover-tip";
import { ZhudongBrandLogo } from "./ZhudongBrandLogo";

interface BackToZhudongButtonProps {
  collapsed: boolean;
  onClick: () => void;
}

export function BackToZhudongButton({
  collapsed,
  onClick,
}: BackToZhudongButtonProps) {
  return (
    <div className="w-0 min-w-full shrink-0 border-e border-t border-border bg-sidebar p-2">
      <HoverTip content="返回诛冬AI管家" side="right">
        <button
          type="button"
          aria-label="返回诛冬AI管家"
          onClick={onClick}
          className={
            collapsed
              ? "flex h-8 w-full items-center justify-center rounded-control border border-border bg-surface text-fg-1 transition-colors hover:bg-subtle"
              : "flex h-8 w-full items-center justify-center gap-2 overflow-hidden whitespace-nowrap rounded-control border border-border bg-surface px-2 text-caption font-medium text-fg-1 transition-colors hover:bg-subtle"
          }
        >
          <ZhudongBrandLogo size={16} showWordmark={false} />
          {!collapsed && <span className="truncate">返回诛冬AI管家</span>}
        </button>
      </HoverTip>
    </div>
  );
}
