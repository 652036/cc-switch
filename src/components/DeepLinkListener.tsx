import { Suspense, lazy, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import type { DeepLinkImportRequest } from "@/lib/api/deeplink";

interface DeeplinkError {
  url: string;
  error: string;
}

const LazyDeepLinkImportDialog = lazy(() =>
  import("@/components/DeepLinkImportDialog").then((m) => ({
    default: m.DeepLinkImportDialog,
  })),
);

export interface IncomingDeepLinkRequest {
  id: number;
  payload: DeepLinkImportRequest;
}

/**
 * Lightweight startup listener for Tauri deep-link events.
 * Keeps `DeepLinkImportDialog` and its confirmation helpers out of the entry chunk
 * until the first `deeplink-import` event arrives.
 */
export function DeepLinkListener() {
  const { t } = useTranslation();
  const [incomingRequest, setIncomingRequest] =
    useState<IncomingDeepLinkRequest | null>(null);
  const nextIdRef = useRef(0);

  useEffect(() => {
    const unlistenImport = listen<DeepLinkImportRequest>(
      "deeplink-import",
      (event) => {
        nextIdRef.current += 1;
        setIncomingRequest({
          id: nextIdRef.current,
          payload: event.payload,
        });
      },
    );

    const unlistenError = listen<DeeplinkError>("deeplink-error", (event) => {
      console.error("Deep link error:", event.payload);
      toast.error(t("deeplink.parseError"), {
        description: event.payload.error,
      });
    });

    return () => {
      unlistenImport.then((fn) => fn());
      unlistenError.then((fn) => fn());
    };
  }, [t]);

  if (!incomingRequest) {
    return null;
  }

  return (
    <Suspense fallback={null}>
      <LazyDeepLinkImportDialog
        listenEvents={false}
        incomingRequest={incomingRequest}
      />
    </Suspense>
  );
}
