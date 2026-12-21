// 上报渠道协议选择按钮：点击后选择 HTTPS/HTTP/WSS/WS/TCP，空地址填入示例地址，已有地址仅切换协议前缀
// Report channel scheme picker button: pick HTTPS/HTTP/WSS/WS/TCP to fill an example URL or swap the existing scheme prefix

import { ChevronDown } from "lucide-react";
import {
	applyChannelScheme,
	detectChannelBadge,
	REPORT_CHANNEL_PRESETS,
	type ReportChannelScheme,
} from "@/admin/lib/report-channels";
import { cn } from "@/admin/lib/utils";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuTrigger,
} from "./ui/dropdown-menu";

export function ReportChannelSchemePicker({
	url,
	onSelectUrl,
	className,
	testId,
}: {
	url: string;
	onSelectUrl: (nextUrl: string) => void;
	className?: string;
	testId?: string;
}) {
	const badge = detectChannelBadge(url);

	const handleSelect = (scheme: ReportChannelScheme) => {
		onSelectUrl(applyChannelScheme(url, scheme));
	};

	return (
		<DropdownMenu>
			<DropdownMenuTrigger asChild>
				<button
					type="button"
					data-testid={testId}
					aria-label={badge}
					className={cn(
						"inline-flex h-9 w-[4.5rem] shrink-0 cursor-pointer items-center justify-center gap-1 rounded-md border border-input bg-background px-2 font-mono text-xs font-medium text-foreground/90 transition-colors hover:bg-accent hover:text-accent-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
						className,
					)}
				>
					<span>{badge}</span>
					<ChevronDown
						className="h-3.5 w-3.5 shrink-0 text-muted-foreground"
						aria-hidden="true"
					/>
				</button>
			</DropdownMenuTrigger>
			<DropdownMenuContent align="start" className="min-w-[14rem]">
				{REPORT_CHANNEL_PRESETS.map((preset) => (
					<DropdownMenuItem
						key={preset.scheme}
						data-testid={testId ? `${testId}-${preset.scheme}` : undefined}
						onSelect={() => handleSelect(preset.scheme)}
						className="flex items-center justify-between gap-3 font-mono text-xs"
					>
						<span className="font-semibold">{preset.label}</span>
						<span className="text-[11px] text-muted-foreground">
							{preset.exampleUrl}
						</span>
					</DropdownMenuItem>
				))}
			</DropdownMenuContent>
		</DropdownMenu>
	);
}
