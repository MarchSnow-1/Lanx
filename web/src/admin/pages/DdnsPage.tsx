// DDNS 管理页：DDNS 列表布局，接入 Lanx 的 DDNS 配置增删改接口
// DDNS management page: DDNS list layout wired to Lanx DDNS profile create, update and delete

import { useCallback, useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import { fetchAdminAgents } from "@/admin/api/agents";
import {
	deleteDdnsProfiles,
	fetchDdnsProfiles,
	fetchDdnsProviders,
} from "@/admin/api/ddns";
import {
	DdnsDialog,
	formatDdnsProviderLabel,
} from "@/admin/components/ddns-dialog";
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
import { buttonVariants } from "@/admin/components/ui/button";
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

export default function DdnsPage() {
	const { t } = useAdminTranslation();
	const loader = useCallback(async (signal: AbortSignal) => {
		const [profiles, providers, agents] = await Promise.all([
			fetchDdnsProfiles(signal),
			fetchDdnsProviders(signal),
			fetchAdminAgents(signal),
		]);
		return { profiles, providers, agents };
	}, []);
	const { data, loading, error, refresh } = useAsyncResource(loader);
	const profiles = useMemo(() => data?.profiles ?? [], [data]);
	const providers = useMemo(() => data?.providers ?? [], [data]);
	const agents = useMemo(() => data?.agents ?? [], [data]);
	const [selected, setSelected] = useState<Set<string>>(new Set());
	const [deleteTargets, setDeleteTargets] = useState<string[] | null>(null);
	const [deleting, setDeleting] = useState(false);

	useEffect(() => {
		if (!error) return;
		toast(t("Error"), {
			description: adminErrorMessage(error),
		});
	}, [error, t]);

	useEffect(() => {
		setSelected((current) => {
			const available = new Set(profiles.map((profile) => profile.id));
			let changed = false;
			const next = new Set<string>();
			for (const id of current) {
				if (available.has(id)) next.add(id);
				else changed = true;
			}
			return changed ? next : current;
		});
	}, [profiles]);

	const allSelected = profiles.length > 0 && selected.size === profiles.length;
	const someSelected = selected.size > 0 && !allSelected;

	const toggleAll = (checked: boolean | "indeterminate") => {
		if (checked === true) {
			setSelected(new Set(profiles.map((profile) => profile.id)));
		} else {
			setSelected(new Set());
		}
	};

	const toggleOne = (profileId: string, checked: boolean | "indeterminate") => {
		setSelected((current) => {
			const next = new Set(current);
			if (checked === true) next.add(profileId);
			else next.delete(profileId);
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

	const handleDelete = async () => {
		if (!deleteTargets || deleting) return;
		setDeleting(true);
		try {
			await deleteDdnsProfiles(deleteTargets);
			const removed = new Set(deleteTargets);
			setSelected((current) => {
				const next = new Set(current);
				for (const id of removed) next.delete(id);
				return next;
			});
			toast(t("Success"));
		} catch (caught) {
			toast(t("Error"), {
				description: adminErrorMessage(caught),
			});
		}
		setDeleting(false);
		setDeleteTargets(null);
		refresh();
	};

	return (
		<div className="px-3">
			<div className="flex flex-col sm:flex-row sm:items-center justify-between w-full gap-3 mt-6 mb-4">
				<h1 className="text-3xl font-bold tracking-tight">{t("DDNS")}</h1>
				<div className="flex gap-2 flex-wrap shrink-0">
					<IconButton
						variant="destructive"
						icon="trash"
						className="text-white"
						data-testid="admin-ddns-bulk-delete"
						onClick={requestBulkDelete}
					/>
					<DdnsDialog providers={providers} agents={agents} onSaved={refresh} />
				</div>
			</div>
			<Table data-testid="admin-ddns-table">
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
						<TableHead className="text-sm">IPv4</TableHead>
						<TableHead className="text-sm">IPv6</TableHead>
						<TableHead className="text-sm">{t("Provider")}</TableHead>
						<TableHead className="text-sm">{t("Domains")}</TableHead>
						<TableHead className="text-sm">
							{t("DDNSForm.BoundAgents")}
						</TableHead>
						<TableHead className="text-sm">
							{t("MaximumRetryAttempts")}
						</TableHead>
						<TableHead className="text-sm">{t("Actions")}</TableHead>
					</TableRow>
				</TableHeader>
				<TableBody>
					{loading && profiles.length === 0 ? (
						<TableRow>
							<TableCell colSpan={10} className="h-24 text-center">
								{t("Loading")}...
							</TableCell>
						</TableRow>
					) : profiles.length ? (
						profiles.map((profile) => {
							const boundNames = agents
								.filter((agent) => agent.ddns_profiles?.includes(profile.id))
								.map(
									(agent) =>
										agent.display_name || agent.hostname || agent.agent_id,
								);
							return (
								<TableRow
									key={profile.id}
									data-state={selected.has(profile.id) && "selected"}
									data-testid={`admin-ddns-row-${profile.id}`}
								>
									<TableCell className="text-xsm">
										<Checkbox
											checked={selected.has(profile.id)}
											onCheckedChange={(checked) =>
												toggleOne(profile.id, checked)
											}
											aria-label={t("Admin.SelectRow")}
										/>
									</TableCell>
									<TableCell className="text-xsm">{profile.id}</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-24 whitespace-normal break-words">
											{profile.name}
										</div>
									</TableCell>
									<TableCell className="text-xsm">
										{profile.enable_ipv4 ? t("Admin.Yes") : t("Admin.No")}
									</TableCell>
									<TableCell className="text-xsm">
										{profile.enable_ipv6 ? t("Admin.Yes") : t("Admin.No")}
									</TableCell>
									<TableCell className="text-xsm">
										{formatDdnsProviderLabel(profile.provider, t)}
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-24 whitespace-normal break-words">
											{profile.domains.join(", ")}
										</div>
									</TableCell>
									<TableCell className="text-xsm">
										<div className="max-w-32 whitespace-normal break-words">
											{boundNames.length > 0 ? boundNames.join(", ") : "—"}
										</div>
									</TableCell>
									<TableCell className="text-xsm">
										{profile.max_retries}
									</TableCell>
									<TableCell className="text-xsm">
										<div className="flex gap-2">
											<DdnsDialog
												profile={profile}
												providers={providers}
												agents={agents}
												onSaved={refresh}
											/>
											<IconButton
												variant="destructive"
												icon="trash"
												className="text-white"
												data-testid={`admin-ddns-delete-${profile.id}`}
												onClick={() => setDeleteTargets([profile.id])}
											/>
										</div>
									</TableCell>
								</TableRow>
							);
						})
					) : (
						<TableRow>
							<TableCell colSpan={10} className="h-24 text-center">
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
							data-testid="admin-ddns-delete-confirm"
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
		</div>
	);
}
