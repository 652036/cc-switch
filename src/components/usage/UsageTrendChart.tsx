import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AreaChart,
  Area,
  XAxis,
  YAxis,
  CartesianGrid,
  Tooltip,
  ResponsiveContainer,
  Legend,
} from "recharts";
import { useUsageTrends } from "@/lib/query/usage";
import { BarChart3, Loader2, Table as TableIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  fmtInt,
  fmtUsd,
  getLocaleFromLanguage,
  parseFiniteNumber,
} from "./format";
import { resolveUsageRange } from "@/lib/usageRange";
import type { UsageRangeSelection } from "@/types/usage";

interface UsageTrendChartProps {
  range: UsageRangeSelection;
  rangeLabel: string;
  appType?: string;
  providerName?: string;
  model?: string;
  refreshIntervalMs: number;
}

export interface UsageTrendStatLike {
  date: string;
  totalInputTokens: number;
  totalOutputTokens: number;
  totalCacheCreationTokens: number;
  totalCacheReadTokens: number;
  totalCost: string | number;
}

export interface UsageTrendChartPoint {
  /** Unique category key for Recharts — must not collide across years. */
  xKey: string;
  rawDate: string;
  /** Short tick label shown on the X axis. */
  label: string;
  /** Fuller label used by the tooltip. */
  tooltipLabel: string;
  hour: number;
  inputTokens: number;
  outputTokens: number;
  cacheCreationTokens: number;
  cacheReadTokens: number;
  cost: number | null;
}

/** Build chart rows from backend trend stats. Exported for unit tests. */
export function buildUsageTrendChartData(
  trends: UsageTrendStatLike[] | undefined,
  options: {
    isHourly: boolean;
    dateLocale: string;
    /** Inclusive range endpoints (unix seconds). Used to decide year labels. */
    startDate: number;
    endDate: number;
  },
): UsageTrendChartPoint[] {
  const { isHourly, dateLocale, startDate, endDate } = options;
  const startYear = new Date(startDate * 1000).getFullYear();
  const endYear = new Date(endDate * 1000).getFullYear();
  const spansMultipleYears = startYear !== endYear;

  return (
    trends?.map((stat) => {
      const pointDate = new Date(stat.date);
      const cost = parseFiniteNumber(stat.totalCost);
      // Prefer a stable unique key from the source timestamp / date string.
      // Falling back to ISO keeps categories unique even if the backend
      // returns sparse points that share the same local MM/DD across years.
      const xKey = stat.date;
      const tooltipLabel = isHourly
        ? pointDate.toLocaleString(dateLocale, {
            year: "numeric",
            month: "2-digit",
            day: "2-digit",
            hour: "2-digit",
            minute: "2-digit",
          })
        : pointDate.toLocaleDateString(dateLocale, {
            year: "numeric",
            month: "2-digit",
            day: "2-digit",
          });
      const label = isHourly
        ? pointDate.toLocaleString(dateLocale, {
            month: "2-digit",
            day: "2-digit",
            hour: "2-digit",
            minute: "2-digit",
          })
        : spansMultipleYears
          ? pointDate.toLocaleDateString(dateLocale, {
              year: "2-digit",
              month: "2-digit",
              day: "2-digit",
            })
          : pointDate.toLocaleDateString(dateLocale, {
              month: "2-digit",
              day: "2-digit",
            });

      return {
        xKey,
        rawDate: stat.date,
        label,
        tooltipLabel,
        hour: pointDate.getHours(),
        inputTokens: stat.totalInputTokens,
        outputTokens: stat.totalOutputTokens,
        cacheCreationTokens: stat.totalCacheCreationTokens,
        cacheReadTokens: stat.totalCacheReadTokens,
        cost: cost ?? null,
      };
    }) || []
  );
}

/** Resolve a tick label by the unique category key (not by filtered tick index). */
export function formatUsageTrendTickLabel(
  xKey: string,
  chartData: UsageTrendChartPoint[],
): string {
  const point = chartData.find((row) => row.xKey === xKey);
  return point?.label ?? xKey;
}

export function createUsageTrendTokenTickFormatter(
  locale: string,
): Intl.NumberFormat {
  return new Intl.NumberFormat(locale, {
    notation: "compact",
    compactDisplay: "short",
    maximumFractionDigits: 1,
  });
}

export function formatUsageTrendTokenTickLabel(
  value: unknown,
  formatter: Intl.NumberFormat,
): string {
  const num = parseFiniteNumber(value);
  if (num == null) return "--";

  return formatter.format(num);
}

export function UsageTrendChart({
  range,
  rangeLabel,
  appType,
  providerName,
  model,
  refreshIntervalMs,
}: UsageTrendChartProps) {
  const { t, i18n } = useTranslation();
  const [showDataTable, setShowDataTable] = useState(false);
  const { startDate, endDate } = resolveUsageRange(range);
  const { data: trends, isLoading } = useUsageTrends(
    range,
    { appType, providerName, model },
    {
      refetchInterval: refreshIntervalMs > 0 ? refreshIntervalMs : false,
    },
  );

  const durationSeconds = Math.max(endDate - startDate, 0);
  const isHourly = durationSeconds <= 24 * 60 * 60;
  const language = i18n.resolvedLanguage || i18n.language || "en";
  const dateLocale = getLocaleFromLanguage(language);
  const tokenTickFormatter = useMemo(
    () => createUsageTrendTokenTickFormatter(dateLocale),
    [dateLocale],
  );

  const chartData = useMemo(
    () =>
      buildUsageTrendChartData(trends, {
        isHourly,
        dateLocale,
        startDate,
        endDate,
      }),
    [trends, isHourly, dateLocale, startDate, endDate],
  );

  if (isLoading) {
    return (
      <div
        role="status"
        aria-live="polite"
        className="flex h-[350px] items-center justify-center rounded-xl bg-card/40 border border-border/50"
      >
        <Loader2
          aria-hidden="true"
          className="h-8 w-8 animate-spin text-muted-foreground"
        />
        <span className="sr-only">
          {t("common.loading", { defaultValue: "Loading..." })}
        </span>
      </div>
    );
  }

  const CustomTooltip = ({ active, payload }: any) => {
    if (active && payload && payload.length) {
      const point = payload[0]?.payload as UsageTrendChartPoint | undefined;
      const heading = point?.tooltipLabel ?? point?.label ?? "";
      return (
        <div className="rounded-lg border bg-background/95 p-3 shadow-lg backdrop-blur-md">
          <p className="mb-2 font-medium">{heading}</p>
          {payload.map((entry: any, index: number) => (
            <div
              key={index}
              className="flex items-center gap-2 text-sm"
              style={{ color: entry.color }}
            >
              <div
                className="h-2 w-2 rounded-full"
                style={{ backgroundColor: entry.color }}
              />
              <span className="font-medium">{entry.name}:</span>
              <span>
                {entry.dataKey === "cost"
                  ? fmtUsd(entry.value, 6)
                  : fmtInt(entry.value, dateLocale)}
              </span>
            </div>
          ))}
        </div>
      );
    }
    return null;
  };

  return (
    <div className="rounded-xl border border-border/50 bg-card/40 p-6 backdrop-blur-sm">
      <div className="mb-6 flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-lg font-semibold">
          {t("usage.trends", "使用趋势")}
        </h3>
        <div className="flex items-center gap-3">
          <p className="text-sm text-muted-foreground">{rangeLabel}</p>
          <Button
            type="button"
            variant="outline"
            size="sm"
            aria-pressed={showDataTable}
            onClick={() => setShowDataTable((prev) => !prev)}
            className="gap-1.5"
          >
            {showDataTable ? (
              <>
                <BarChart3 aria-hidden="true" className="h-3.5 w-3.5" />
                {t("usage.showChart", { defaultValue: "View chart" })}
              </>
            ) : (
              <>
                <TableIcon aria-hidden="true" className="h-3.5 w-3.5" />
                {t("usage.showDataTable", { defaultValue: "View data table" })}
              </>
            )}
          </Button>
        </div>
      </div>

      {!showDataTable && (
        <div
          className="h-[350px] w-full"
          role="img"
          aria-label={`${t("usage.trends", "使用趋势")} (${rangeLabel})`}
        >
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart
              data={chartData}
              margin={{ top: 10, right: 10, left: 0, bottom: 0 }}
            >
              <defs>
                <linearGradient id="colorInput" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor="#3b82f6" stopOpacity={0.2} />
                  <stop offset="95%" stopColor="#3b82f6" stopOpacity={0} />
                </linearGradient>
                <linearGradient id="colorOutput" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor="#22c55e" stopOpacity={0.2} />
                  <stop offset="95%" stopColor="#22c55e" stopOpacity={0} />
                </linearGradient>
                <linearGradient
                  id="colorCacheCreation"
                  x1="0"
                  y1="0"
                  x2="0"
                  y2="1"
                >
                  <stop offset="5%" stopColor="#f97316" stopOpacity={0.2} />
                  <stop offset="95%" stopColor="#f97316" stopOpacity={0} />
                </linearGradient>
                <linearGradient id="colorCacheRead" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor="#a855f7" stopOpacity={0.2} />
                  <stop offset="95%" stopColor="#a855f7" stopOpacity={0} />
                </linearGradient>
              </defs>
              <CartesianGrid
                strokeDasharray="3 3"
                vertical={false}
                stroke="hsl(var(--border))"
                opacity={0.4}
              />
              <XAxis
                dataKey="xKey"
                axisLine={false}
                tickLine={false}
                tick={{ fill: "hsl(var(--muted-foreground))", fontSize: 12 }}
                dy={10}
                tickFormatter={(value) =>
                  formatUsageTrendTickLabel(String(value), chartData)
                }
                allowDuplicatedCategory={false}
              />
              <YAxis
                yAxisId="tokens"
                width={72}
                axisLine={false}
                tickLine={false}
                tickMargin={8}
                tick={{ fill: "hsl(var(--muted-foreground))", fontSize: 12 }}
                tickFormatter={(value) =>
                  formatUsageTrendTokenTickLabel(value, tokenTickFormatter)
                }
              />
              <YAxis
                yAxisId="cost"
                orientation="right"
                width={56}
                axisLine={false}
                tickLine={false}
                tickMargin={8}
                tick={{ fill: "hsl(var(--muted-foreground))", fontSize: 12 }}
                tickFormatter={(value) => `$${value}`}
              />
              <Tooltip content={<CustomTooltip />} />
              <Legend />
              <Area
                yAxisId="tokens"
                type="monotone"
                dataKey="inputTokens"
                name={t("usage.inputTokens", "输入 Tokens")}
                stroke="#3b82f6"
                fillOpacity={1}
                fill="url(#colorInput)"
                strokeWidth={2}
              />
              <Area
                yAxisId="tokens"
                type="monotone"
                dataKey="outputTokens"
                name={t("usage.outputTokens", "输出 Tokens")}
                stroke="#22c55e"
                fillOpacity={1}
                fill="url(#colorOutput)"
                strokeWidth={2}
              />
              <Area
                yAxisId="tokens"
                type="monotone"
                dataKey="cacheCreationTokens"
                name={t("usage.cacheCreationTokens", "缓存创建")}
                stroke="#f97316"
                fillOpacity={1}
                fill="url(#colorCacheCreation)"
                strokeWidth={2}
              />
              <Area
                yAxisId="tokens"
                type="monotone"
                dataKey="cacheReadTokens"
                name={t("usage.cacheReadTokens", "缓存命中")}
                stroke="#a855f7"
                fillOpacity={1}
                fill="url(#colorCacheRead)"
                strokeWidth={2}
              />
              <Area
                yAxisId="cost"
                type="monotone"
                dataKey="cost"
                name={t("usage.cost", "成本")}
                stroke="#f43f5e"
                fill="none"
                strokeWidth={2}
                strokeDasharray="4 4"
              />
            </AreaChart>
          </ResponsiveContainer>
        </div>
      )}

      <div
        className={
          showDataTable
            ? "max-h-[350px] overflow-auto rounded-lg border border-border/50"
            : "sr-only"
        }
      >
        <table className="w-full text-sm text-left">
          <caption className={showDataTable ? "sr-only" : undefined}>
            {t("usage.trendTableCaption", {
              range: rangeLabel,
              defaultValue: `Usage trends data (${rangeLabel})`,
            })}
          </caption>
          <thead className="bg-muted/50 text-xs text-muted-foreground">
            <tr>
              <th scope="col" className="px-3 py-2 font-medium">
                {t("usage.dateColumn", { defaultValue: "Time" })}
              </th>
              <th scope="col" className="px-3 py-2 font-medium text-right">
                {t("usage.inputTokens", "输入 Tokens")}
              </th>
              <th scope="col" className="px-3 py-2 font-medium text-right">
                {t("usage.outputTokens", "输出 Tokens")}
              </th>
              <th scope="col" className="px-3 py-2 font-medium text-right">
                {t("usage.cacheCreationTokens", "缓存创建")}
              </th>
              <th scope="col" className="px-3 py-2 font-medium text-right">
                {t("usage.cacheReadTokens", "缓存命中")}
              </th>
              <th scope="col" className="px-3 py-2 font-medium text-right">
                {t("usage.cost", "成本")}
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-border/50">
            {chartData.length === 0 ? (
              <tr>
                <td
                  colSpan={6}
                  className="px-3 py-6 text-center text-muted-foreground"
                >
                  {t("usage.noTrendData", {
                    defaultValue: "No usage data available for this range.",
                  })}
                </td>
              </tr>
            ) : (
              chartData.map((row) => (
                <tr key={row.xKey} className="hover:bg-muted/30">
                  <th
                    scope="row"
                    className="px-3 py-2 font-normal whitespace-nowrap"
                  >
                    {row.tooltipLabel}
                  </th>
                  <td className="px-3 py-2 text-right font-mono">
                    {fmtInt(row.inputTokens, dateLocale)}
                  </td>
                  <td className="px-3 py-2 text-right font-mono">
                    {fmtInt(row.outputTokens, dateLocale)}
                  </td>
                  <td className="px-3 py-2 text-right font-mono">
                    {fmtInt(row.cacheCreationTokens, dateLocale)}
                  </td>
                  <td className="px-3 py-2 text-right font-mono">
                    {fmtInt(row.cacheReadTokens, dateLocale)}
                  </td>
                  <td className="px-3 py-2 text-right font-mono">
                    {fmtUsd(row.cost, 6)}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}
