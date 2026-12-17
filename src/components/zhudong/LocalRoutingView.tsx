import { ArrowRightLeft, Route, ShieldCheck, Zap } from "lucide-react";
import type { AppId } from "@/lib/api/types";
import { AppPageHeader } from "@/components/shell/AppPageHeader";
import { RoutingSection } from "@/components/settings/sections/RoutingSection";
import { SettingsBody } from "@/components/settings/SettingsLayout";

interface LocalRoutingViewProps {
  onOpenApp: (app: AppId) => void;
}

export function LocalRoutingView({ onOpenApp }: LocalRoutingViewProps) {
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <AppPageHeader
        icon={<Route className="h-5 w-5 text-action-text" strokeWidth={1.7} />}
        title="本地路由"
        subtitle="跨协议代理转发 · 故障转移 · 整流优化"
      />

      <div
        id="main-content"
        className="min-h-0 flex-1 overflow-y-auto scroll-stable"
      >
        <SettingsBody>
          {/* Ivory Gallery Quick Guide Banner */}
          <section className="zd-hero rounded-panel p-5 space-y-3">
            <div className="flex items-center gap-2 text-[15px] font-semibold text-fg-1">
              <ArrowRightLeft className="h-4 w-4 text-action-text" />
              <span>为什么开启本地反代路由？</span>
            </div>
            <p className="m-0 text-caption leading-relaxed text-fg-2">
              内置 CC Switch 本地路由服务可在您的本机透明转换协议，让{" "}
              <strong className="text-fg-1">
                Claude Code / Claude Desktop
              </strong>{" "}
              无缝调用诛冬API 上的 GPT、DeepSeek、GLM、Kimi
              等任意模型，同时支持多线路故障自动转移与本机用量精准记录。
            </p>
            <div className="grid grid-cols-1 gap-2.5 pt-1 sm:grid-cols-3 text-[12px]">
              <div className="rounded-control border border-border bg-card/80 p-3">
                <div className="flex items-center gap-1.5 font-semibold text-fg-1">
                  <Zap className="h-3.5 w-3.5 text-action-text" />
                  1. 启动本地服务
                </div>
                <p className="m-0 mt-1 text-fg-2">
                  在下方点击「启动」监听 127.0.0.1:15721
                </p>
              </div>
              <div className="rounded-control border border-border bg-card/80 p-3">
                <div className="flex items-center gap-1.5 font-semibold text-fg-1">
                  <ArrowRightLeft className="h-3.5 w-3.5 text-action-text" />
                  2. 在应用页打开接管
                </div>
                <p className="m-0 mt-1 text-fg-2">
                  在「我的 AI 应用」开启「经由本地反代路由」后点启用
                </p>
              </div>
              <div className="rounded-control border border-border bg-card/80 p-3">
                <div className="flex items-center gap-1.5 font-semibold text-fg-1">
                  <ShieldCheck className="h-3.5 w-3.5 text-action-text" />
                  3. 随时一键退回直连
                </div>
                <p className="m-0 mt-1 text-fg-2">
                  停止服务或点击「全部回到直连」可自动恢复原配置
                </p>
              </div>
            </div>
          </section>

          {/* Embedded upstream CC Switch RoutingSection */}
          <RoutingSection onOpenApp={onOpenApp} />
        </SettingsBody>
      </div>
    </div>
  );
}
