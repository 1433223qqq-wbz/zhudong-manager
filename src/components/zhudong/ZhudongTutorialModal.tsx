import { useEffect, useRef, useState } from "react";
import { AlertCircle, ExternalLink, PlayCircle, RefreshCw } from "lucide-react";
import { toast } from "@/lib/toast";
import { settingsApi } from "@/lib/api/settings";
import {
  ZHUDONG_TUTORIAL_CHAPTERS,
  ZHUDONG_TUTORIAL_PAGE_URL,
  ZHUDONG_TUTORIAL_VIDEO_URL,
} from "@/config/zhudongCatalog";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";

interface ZhudongTutorialModalProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function ZhudongTutorialModal({
  open,
  onOpenChange,
}: ZhudongTutorialModalProps) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const pendingSeekRef = useRef<number | null>(null);
  const [activeIndex, setActiveIndex] = useState(0);
  const [loadError, setLoadError] = useState(false);
  const [reloadNonce, setReloadNonce] = useState(0);

  useEffect(() => {
    if (!open) {
      pendingSeekRef.current = null;
      setActiveIndex(0);
      const el = videoRef.current;
      if (el) {
        try {
          el.pause();
        } catch {
          // ignore pause errors
        }
      }
      return;
    }
    setLoadError(false);
  }, [open]);

  const syncActiveChapter = (timeSec: number) => {
    let idx = 0;
    for (let i = 0; i < ZHUDONG_TUTORIAL_CHAPTERS.length; i++) {
      if (timeSec + 0.5 >= ZHUDONG_TUTORIAL_CHAPTERS[i].timeSec) {
        idx = i;
      }
    }
    setActiveIndex(idx);
  };

  const handleJumpChapter = (index: number, timeSec: number) => {
    setActiveIndex(index);
    pendingSeekRef.current = timeSec;
    if (loadError) {
      setLoadError(false);
      setReloadNonce((n) => n + 1);
      return;
    }
    const el = videoRef.current;
    if (!el) return;

    const seekAndPlay = () => {
      try {
        el.currentTime = timeSec;
      } catch {
        // ignore seek failures before metadata
      }
      const playPromise = el.play();
      if (playPromise && typeof playPromise.catch === "function") {
        playPromise.catch(() => undefined);
      }
    };

    if (el.readyState >= 1) {
      pendingSeekRef.current = null;
      seekAndPlay();
    } else if (
      !(
        el.readyState === 0 &&
        el.networkState === HTMLMediaElement.NETWORK_LOADING
      )
    ) {
      el.load();
    }
  };

  const handleOpenInBrowser = async () => {
    try {
      await settingsApi.openExternal(ZHUDONG_TUTORIAL_PAGE_URL);
    } catch (error) {
      toast.error("打开网页教程失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleRetryVideo = () => {
    setLoadError(false);
    setReloadNonce((n) => n + 1);
  };

  const videoSrc =
    reloadNonce > 0
      ? `${ZHUDONG_TUTORIAL_VIDEO_URL}?r=${reloadNonce}`
      : ZHUDONG_TUTORIAL_VIDEO_URL;

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        zIndex="top"
        className="max-h-[92vh] max-w-[880px] overflow-y-auto border border-border p-0"
      >
        <DialogHeader className="border-b border-border bg-subtle/40 px-6 py-4">
          <div className="flex items-center gap-2.5">
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-action-soft text-action-text">
              <PlayCircle className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <DialogTitle className="text-[16px]">
                诛冬AI管家 3 分钟客户上手视频教程
              </DialogTitle>
              <DialogDescription className="mt-0.5 text-caption">
                覆盖下载安装、账号登录、充值探测、安装客户端、建密钥接入、全家桶配置与今日/七日账单核对
              </DialogDescription>
            </div>
          </div>
        </DialogHeader>

        <div className="space-y-4 px-6 py-4">
          <div className="relative aspect-video w-full overflow-hidden rounded-panel border border-border bg-[#141210] shadow-v7-sm">
            {loadError ? (
              <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center text-[#f5f0e7]">
                <AlertCircle className="h-8 w-8 text-warning" />
                <div className="space-y-1">
                  <p className="m-0 text-[14px] font-semibold">
                    视频流加载失败或网络受限
                  </p>
                  <p className="m-0 text-caption text-[#b8afa2]">
                    可点击重试，或直接在系统浏览器中打开官网视频教程页面观看
                  </p>
                </div>
                <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    onClick={handleRetryVideo}
                  >
                    <RefreshCw className="h-3.5 w-3.5" />
                    重新加载
                  </Button>
                  <Button
                    type="button"
                    variant="solid"
                    size="compact"
                    onClick={() => void handleOpenInBrowser()}
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                    在浏览器中打开教程
                  </Button>
                </div>
              </div>
            ) : (
              <video
                key={reloadNonce}
                ref={videoRef}
                controls
                playsInline
                preload="metadata"
                src={videoSrc}
                onLoadedMetadata={(e) => {
                  if (pendingSeekRef.current !== null) {
                    const sec = pendingSeekRef.current;
                    pendingSeekRef.current = null;
                    try {
                      e.currentTarget.currentTime = sec;
                    } catch {
                      // ignore seek failures
                    }
                    const p = e.currentTarget.play();
                    if (p && typeof p.catch === "function") {
                      p.catch(() => undefined);
                    }
                  }
                }}
                onTimeUpdate={(e) =>
                  syncActiveChapter(e.currentTarget.currentTime || 0)
                }
                onError={() => setLoadError(true)}
                className="h-full w-full bg-[#141210] object-contain"
              />
            )}
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2 text-caption text-fg-2">
              <span className="font-medium text-fg-1">
                点击章节快速跳转（共 3 分 33 秒）
              </span>
              <span className="text-[11.5px] text-fg-3">
                支持双击视频全屏与进度条随拖秒开
              </span>
            </div>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
              {ZHUDONG_TUTORIAL_CHAPTERS.map((chapter, idx) => {
                const isActive = idx === activeIndex;
                return (
                  <button
                    key={chapter.timeLabel}
                    type="button"
                    onClick={() => handleJumpChapter(idx, chapter.timeSec)}
                    className={cn(
                      "flex items-center gap-2 rounded-control border px-2.5 py-2 text-start text-[12px] font-medium transition-[border-color,background-color,color,transform] duration-150 active:scale-[0.985]",
                      isActive
                        ? "border-[var(--zd-brand)] bg-action-soft text-action-text"
                        : "border-border bg-surface text-fg-2 hover:border-border-strong hover:bg-subtle hover:text-fg-1",
                    )}
                  >
                    <span
                      className={cn(
                        "shrink-0 rounded px-1.5 py-0.5 font-mono text-[10.5px] font-semibold tabular-nums",
                        isActive
                          ? "bg-action text-action-fg"
                          : "bg-subtle text-action-text",
                      )}
                    >
                      {chapter.timeLabel}
                    </span>
                    <span className="min-w-0 truncate">{chapter.title}</span>
                  </button>
                );
              })}
            </div>
          </div>
        </div>

        <DialogFooter className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-subtle/30 px-6 py-3">
          <Button
            type="button"
            variant="quiet"
            size="compact"
            onClick={() => void handleOpenInBrowser()}
          >
            <ExternalLink className="h-3.5 w-3.5 text-action-text" />
            在浏览器中打开网页教程
          </Button>
          <Button
            type="button"
            variant="neutral"
            size="compact"
            onClick={() => onOpenChange(false)}
          >
            关闭
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
