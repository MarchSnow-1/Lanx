// 服务监控管理页：服务列表布局，接入 Lanx 的服务目标增删改接口
// Service monitoring management page: service list layout wired to Lanx service target create/update/delete

import { Eraser } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import {
	clearServiceHistory,
	deleteAdminService,
	fetchAdminServices,
} from "@/admin/api/services";
import { ServiceDialog } from "@/admin/components/service-dialog";
import {
	AlertDialog,
	AlertDialogAction,
	AlertDialogCancel,
	AlertDialogContent,
	AlertDialogDescription,
	AlertDialogFooter,
	AlertDialogHeader,
	AlertDialogTitle,
} from "@/admin/components/ui/alert-dialog";
import { Button, buttonVariants } from "@/admin/components/ui/button";
import { Checkbox } from "@/admin/components/ui/checkbox";
import {
	Table,
	TableBody,
	TableCell,
	TableHead,
	TableHeader,
	TableRow,
} from "@/admin/components/ui/table";
import { IconButton } from "@/admin/components/xui/icon-button";
import { useAsyncResource } from "@/admin/hooks/useAsyncResource";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { ServiceKind } from "@/admin/types/admin";

const KIND_LABELS: Record<ServiceKind, string> = {
	http: "HTTP",
	https: "HTTPS",
	tcp: "TCP",
	icmp: "ICMP",
};

export default function ServicePage() {
	const { t } = useAdminTranslation();
	const loader = useCallback(
		(signal: AbortSignal) => fetchAdminServices(signal),
		[],
	);
	const { data, loading, error, refresh } = useAsyncResource(loader);
	const services = useMemo(() => data ?? [], [data]);
	const [selected, setSelected] = useState<Set<string>>(new Set());
	const [deleteTargets, setDeleteTargets] = useState<string[] | null>(null);
	const [deleting, setDeleting] = useState(false);
	const [clearHistoryOpen, setClearHistoryOpen] = useState(false);
	const [clearingHistory, setClearingHistory] = useState(false);

	useEffect(() => {
		if (!error) return;
		toast(t("Error"), {
			description: adminErrorMessage(error),
		});
	}, [error, t]);

	useEffect(() => {
		setSelected((current) => {
			const available = new Set(services.map((service) => service.id));
			let changed = false;
			const next = new Set<string>();
			for (const id of current) {
				if (available.has(id)) next.add(id);
				else changed = true;
			}
			return changed ? next : current;
		});
	}, [services]);

	const allSelected = services.length > 0 && selected.size === services.length;
	const someSelected = selected.size > 0 && !allSelected;

	const toggleAll = (checked: boolean | "indeterminate") => {
		if (checked === true) {
			setSelected(new Set(services.map((service) => service.id)));
		} else {
			setSelected(new Set());
		}
	};

	const toggleOne = (serviceId: string, checked: boolean | "indeterminate") => {
		setSelected((current) => {
			const next = new Set(current);
			if (checked === true) next.add(serviceId);
			else next.delete(serviceId);
			return next;
		});
	};

	const requestBulkDelete = () => {
		if (selected.size < 1) {
			toast(t("Error"), { description: t("Results.NoRowsAreSelected") });
			return;
		}
		setDeleteTargets([...selected]);
	};

	const handleClearHistory = async () => {
		if (clearingHistory) return;
		setClearingHistory(true);
		try {
			const deleted = await clearServiceHistory();
			toast(t("Admin.ServiceHistoryCleared", { count: deleted }));
		} catch (caught) {
			toast(t("Error"), {
				description: adminErrorMessage(caught),
			});
		} finally {
			setClearingHistory(false);
			setClearHistoryOpen(false);
		}
	};

	const handleDelete = async () => {
		if (!deleteTargets || deleting) return;
		setDeleting(true);
		let failed = false;
		for (const id of deleteTargets) {
			try {
				await deleteAdminService(id);
				setSelected((current) => {
					const next = new Set(current);
					next.delete(id);
					return next;
				});
			} catch (caught) {
				failed = true;
				toast(t("Error"), {
					description: adminErrorMessage(caught),
				});
			}
		}
		setDeleting(false);
		setDeleteTargets(null);
		if (!failed) toast(t("Success"));
		refresh();
	};

	return (
		<div className="px-3">
			<div className="flex flex-col sm:flex-row sm:items-center justify-between w-full gap-3 mt-6 mb-4">
				<h1 className="text-3xl font-bold tracking-tight">{t("Service")}</h1>
				<div className="flex gap-2 flex-wrap shrink-0">
					<Button
						type="button"
						variant="outline"
						data-testid="admin-clear-service-history"
						disabled={clearingHistory}
						onClick={() => setClearHistoryOpen(true)}
						className="h-10 rounded-lg"
					>
						<Eraser aria-hidden="true" />
						<span>{t("Admin.ClearServiceHistory")}</span>
					</Button>
					<IconButton
						variant="destructive"
						icon="trash"
						className="text-white"
						data-testid="admin-service-bulk-delete"
						onClick={requestBulkDelete}
					/>
					<ServiceDialog onSaved={refresh} />
				</div>
			</div>
			<Table data-testid="admin-services-table">
				<TableHeader>
					<TableRow>
						<TableHead className="text-sm">
							<Checkbox
								checked={
									allSelected ? true : someSelected ? "indeterminate" : false
								}
								onCheckedChange={toggleAll}
								aria-label={t("Admin.SelectAll")}
							/>
						</TableHead>
						<TableHead className="text-sm">ID</TableHead>
						<TableHead className="text-sm">{t("Name")}</TableHead>
						<TableHead className="text-sm">{t("Target")}</TableHead>
						<TableHead className="text-sm">{t("Admin.ServiceKind")}</TableHead>
						<TableHead className="text-sm">{t("Interval")}</TableHead>
						<TableHead className="text-sm">{t("Admin.TimeoutMs")}</TableHead>
						<TableHead className="text-sm">{t("Admin.Enabled")}</TableHead>
						<TableHead className="text-sm">{t("Actions")}</TableHead>
					</TableRow>
				</TableHeader>
				<TableBody>
					{loading && services.length === 0 ? (
						<TableRow>
							<TableCell colSpan={9} className="h-24 text-center">
								{t("Loading")}...
							</TableCell>
						</TableRow>
					) : services.length ? (
						services.map((service) => (
							<TableRow
								key={service.id}
								data-state={selected.has(service.id) && "selected"}
								data-testid={`admin-service-row-${service.id}`}
							>
								<TableCell className="text-xsm">
									<Checkbox
										checked={selected.has(service.id)}
										onCheckedChange={(checked) =>
											toggleOne(service.id, checked)
										}
										aria-label={t("Admin.SelectRow")}
									/>
								</TableCell>
								<TableCell className="text-xsm">{service.id}</TableCell>
								<TableCell className="text-xsm">
									<div className="max-w-24 whitespace-normal break-words">
										{service.name}
									</div>
								</TableCell>
								<TableCell className="text-xsm">
									<div className="max-w-24 whitespace-normal break-words">
										{service.target}
									</div>
								</TableCell>
								<TableCell className="text-xsm">
									{KIND_LABELS[service.kind]}
								</TableCell>
								<TableCell className="text-xsm">
									{service.interval_seconds}
								</TableCell>
								<TableCell className="text-xsm">{service.timeout_ms}</TableCell>
								<TableCell className="text-xsm">
									{service.enabled ? t("Admin.Yes") : t("Admin.No")}
								</TableCell>
								<TableCell className="text-xsm">
									<div className="flex gap-2">
										<ServiceDialog service={service} onSaved={refresh} />
										<IconButton
											variant="destructive"
											icon="trash"
											className="text-white"
											data-testid={`admin-service-delete-${service.id}`}
											onClick={() => setDeleteTargets([service.id])}
										/>
									</div>
								</TableCell>
							</TableRow>
						))
					) : (
						<TableRow>
							<TableCell colSpan={9} className="h-24 text-center">
								{t("NoResults")}
							</TableCell>
						</TableRow>
					)}
				</TableBody>
			</Table>
			<AlertDialog
				open={deleteTargets !== null}
				onOpenChange={(next) => {
					if (!next) setDeleteTargets(null);
				}}
			>
				<AlertDialogContent className="sm:max-w-lg">
					<AlertDialogHeader>
						<AlertDialogTitle>{t("ConfirmDeletion")}</AlertDialogTitle>
						<AlertDialogDescription>
							{t("Results.ThisOperationIsUnrecoverable")}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogCancel>{t("Close")}</AlertDialogCancel>
						<AlertDialogAction
							data-testid="admin-service-delete-confirm"
							className={buttonVariants({
								variant: "destructive",
								className: "text-white",
							})}
							onClick={(event) => {
								event.preventDefault();
								void handleDelete();
							}}
						>
							{t("Confirm")}
						</AlertDialogAction>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>
			<AlertDialog open={clearHistoryOpen} onOpenChange={setClearHistoryOpen}>
				<AlertDialogContent className="sm:max-w-lg">
					<AlertDialogHeader>
						<AlertDialogTitle>
							{t("Admin.ClearServiceHistory")}
						</AlertDialogTitle>
						<AlertDialogDescription>
							{t("Admin.ConfirmClearServiceHistory")}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogCancel>{t("Close")}</AlertDialogCancel>
						<AlertDialogAction
							data-testid="admin-clear-service-history-confirm"
							className={buttonVariants({
								variant: "destructive",
								className: "text-white",
							})}
							onClick={(event) => {
								event.preventDefault();
								void handleClearHistory();
							}}
						>
							{t("Confirm")}
						</AlertDialogAction>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>
		</div>
	);
}
