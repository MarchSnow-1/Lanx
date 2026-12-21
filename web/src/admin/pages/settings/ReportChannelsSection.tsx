// 上报渠道列表区块：管理用于生成安装命令的有序上报渠道地址（增删、排序、协议预设选择）
// Report channels section: manages ordered report channel URLs for install commands (add, remove, reorder, scheme preset picker)

import { ArrowDown, ArrowUp, Plus, Trash2 } from "lucide-react";
import { InfoTooltip } from "@/admin/components/info-tooltip";
import { ReportChannelSchemePicker } from "@/admin/components/report-channel-scheme-select";
import { Button } from "@/admin/components/ui/button";
import { Input } from "@/admin/components/ui/input";
import { MAX_REPORT_CHANNELS } from "@/admin/lib/report-channels";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";

interface ReportChannelsSectionProps {
	channelList: string[];
	error?: string;
	onAdd: () => void;
	onUpdate: (index: number, value: string) => void;
	onMove: (index: number, delta: -1 | 1) => void;
	onRemove: (index: number) => void;
}

export function ReportChannelsSection({
	channelList,
	error,
	onAdd,
	onUpdate,
	onMove,
	onRemove,
}: ReportChannelsSectionProps) {
	const { t } = useAdminTranslation();

	return (
		<div
			className="border-t pt-4 space-y-4"
			data-testid="admin-setting-report-channels"
		>
			<div className="flex flex-wrap items-center justify-between gap-2">
				<div className="flex items-center gap-2">
					<h3 className="text-sm font-medium text-foreground">
						{t("Admin.ReportChannels")}
					</h3>
					<span className="text-xs text-muted-foreground">
						{t("Admin.InstallCommandOnly")}
					</span>
					<InfoTooltip content={t("Admin.ReportChannelsHint")} />
				</div>
				<Button
					type="button"
					variant="outline"
					size="sm"
					data-testid="admin-setting-report-channel-add"
					disabled={channelList.length >= MAX_REPORT_CHANNELS}
					onClick={onAdd}
					className="h-8 gap-1.5"
				>
					<Plus className="h-3.5 w-3.5" aria-hidden="true" />
					<span>{t("Admin.AddReportChannel")}</span>
				</Button>
			</div>
			{channelList.length === 0 ? (
				<p className="text-xs text-muted-foreground">
					{t("Admin.ReportChannelsEmpty")}
				</p>
			) : (
				<div className="space-y-2">
					{channelList.map((url, index) => (
						<div
							key={`report-channel-${index}`}
							className="flex items-center gap-2"
							data-testid={`admin-setting-report-channel-row-${index}`}
						>
							<span className="w-6 shrink-0 text-center font-mono text-xs text-muted-foreground">
								{index + 1}
							</span>
							<ReportChannelSchemePicker
								url={url}
								testId={`admin-setting-report-channel-scheme-${index}`}
								onSelectUrl={(nextUrl) => onUpdate(index, nextUrl)}
							/>
							<Input
								className="h-9 min-w-0 flex-1 font-mono text-xs"
								data-testid={`admin-setting-report-channel-input-${index}`}
								placeholder="https://example.com:9528"
								value={url}
								onChange={(event) => onUpdate(index, event.target.value)}
							/>
							<Button
								type="button"
								variant="ghost"
								size="icon"
								className="h-8 w-8 shrink-0"
								aria-label={t("Admin.MoveUp")}
								data-testid={`admin-setting-report-channel-up-${index}`}
								disabled={index === 0}
								onClick={() => onMove(index, -1)}
							>
								<ArrowUp className="h-3.5 w-3.5" aria-hidden="true" />
							</Button>
							<Button
								type="button"
								variant="ghost"
								size="icon"
								className="h-8 w-8 shrink-0"
								aria-label={t("Admin.MoveDown")}
								data-testid={`admin-setting-report-channel-down-${index}`}
								disabled={index === channelList.length - 1}
								onClick={() => onMove(index, 1)}
							>
								<ArrowDown className="h-3.5 w-3.5" aria-hidden="true" />
							</Button>
							<Button
								type="button"
								variant="ghost"
								size="icon"
								className="h-8 w-8 shrink-0 text-muted-foreground hover:text-destructive"
								aria-label={t("Delete")}
								data-testid={`admin-setting-report-channel-remove-${index}`}
								onClick={() => onRemove(index)}
							>
								<Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
							</Button>
						</div>
					))}
				</div>
			)}
			{error ? (
				<p role="alert" className="text-xs font-medium text-destructive">
					{error}
				</p>
			) : null}
		</div>
	);
}
