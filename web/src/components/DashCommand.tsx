// 移植并适配自 NezhaDash 的命令面板，提供页面搜索与快捷跳转
//
// Command palette ported and adapted from NezhaDash for page search and quick navigation

import { Activity, Home, Languages, Moon, Sun, SunMoon } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { useCommand } from "@/app/context/command-context";
import { useServerData } from "@/app/context/server-data-context";
import { useTheme } from "@/components/ThemeProvider";
import {
	CommandDialog,
	CommandEmpty,
	CommandGroup,
	CommandInput,
	CommandItem,
	CommandList,
	CommandSeparator,
} from "@/components/ui/command";
import { safeLocalStorage } from "@/lib/storage";
import { LANGUAGE_ITEMS, useTranslations } from "@/lib/use-translations";

export function DashCommand() {
	const [search, setSearch] = useState("");
	const { data } = useServerData();
	const { isOpen, closeCommand, toggleCommand } = useCommand();
	const navigate = useNavigate();
	const { i18n } = useTranslation();
	const { setTheme } = useTheme();
	const t = useTranslations("DashCommand");

	useEffect(() => {
		const down = (e: KeyboardEvent) => {
			if (e.key === "k" && (e.metaKey || e.ctrlKey)) {
				e.preventDefault();
				toggleCommand();
			}
		};

		document.addEventListener("keydown", down);
		return () => document.removeEventListener("keydown", down);
	}, [toggleCommand]);

	if (!data?.result) return null;

	const sortedServers = [...data.result].sort((a, b) => {
		const displayIndexDiff = (b.display_index || 0) - (a.display_index || 0);
		if (displayIndexDiff !== 0) return displayIndexDiff;
		return a.id.localeCompare(b.id);
	});

	const languageShortcuts = LANGUAGE_ITEMS.map((item) => ({
		keywords: ["language", "locale", item.code.toLowerCase()],
		icon: <Languages />,
		label: item.name,
		action: () => {
			safeLocalStorage.setItem("language", item.code);
			void i18n.changeLanguage(item.code);
		},
		value: `language ${item.name.toLowerCase()} ${item.code}`,
	}));

	const shortcuts = [
		{
			keywords: ["home", "homepage"],
			icon: <Home />,
			label: t("Home"),
			action: () => navigate("/"),
		},
		{
			keywords: ["network", "latency", "charts", "monitoring"],
			icon: <Activity />,
			label: t("NetworkCharts"),
			action: () => navigate("/network"),
		},
		{
			keywords: ["light", "theme", "lightmode"],
			icon: <Sun />,
			label: t("ToggleLightMode"),
			action: () => setTheme("light"),
		},
		{
			keywords: ["dark", "theme", "darkmode"],
			icon: <Moon />,
			label: t("ToggleDarkMode"),
			action: () => setTheme("dark"),
		},
		{
			keywords: ["system", "theme", "systemmode"],
			icon: <SunMoon />,
			label: t("ToggleSystemMode"),
			action: () => setTheme("system"),
		},
		...languageShortcuts,
	].map((item) => ({
		...item,
		value: `${item.keywords.join(" ")} ${item.label}`,
	}));

	return (
		<CommandDialog open={isOpen} onOpenChange={closeCommand}>
			<CommandInput
				placeholder={t("TypeCommand")}
				value={search}
				onValueChange={setSearch}
			/>
			<CommandList className="border-t">
				<CommandEmpty>{t("NoResults")}</CommandEmpty>
				<CommandGroup heading={t("Servers")}>
					{sortedServers.map((server) => (
						<CommandItem
							key={server.id}
							value={server.name}
							onSelect={() => {
								navigate(`/server/${server.id}`);
								closeCommand();
							}}
						>
							{server.online_status ? (
								<span className="h-2 w-2 shrink-0 self-center rounded-full bg-green-500" />
							) : (
								<span className="h-2 w-2 shrink-0 self-center rounded-full bg-red-500" />
							)}
							<span>{server.name}</span>
						</CommandItem>
					))}
				</CommandGroup>
				<CommandSeparator />

				<CommandGroup heading={t("Shortcuts")}>
					{shortcuts.map((item) => (
						<CommandItem
							key={item.label}
							value={item.value}
							onSelect={() => {
								item.action();
								closeCommand();
							}}
						>
							{item.icon}
							<span>{item.label}</span>
						</CommandItem>
					))}
				</CommandGroup>
			</CommandList>
		</CommandDialog>
	);
}
