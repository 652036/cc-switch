import { Toaster as SonnerToaster } from "sonner";
import { useTheme } from "@/components/theme-provider";

export function Toaster() {
  const { theme } = useTheme();

  // 将应用主题映射到 Sonner 的主题
  // 如果是 "system"，Sonner 会自己处理
  const sonnerTheme = theme === "system" ? "system" : theme;

  return (
    <SonnerToaster
      position="top-center"
      richColors
      closeButton
      visibleToasts={4}
      theme={sonnerTheme}
      toastOptions={{
        duration: Infinity,
        classNames: {
          toast:
            "group rounded-md border bg-background text-foreground shadow-lg focus-ring",
          title: "text-sm font-semibold",
          description: "text-sm text-muted-foreground",
          closeButton:
            "absolute right-2 top-2 min-h-6 min-w-6 rounded-full p-1 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-ring",
          actionButton:
            "rounded-md bg-primary px-3 py-1 text-xs font-medium text-primary-foreground transition-colors hover:bg-primary/90 focus-ring",
        },
      }}
    />
  );
}
