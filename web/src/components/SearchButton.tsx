// 移植并适配自 NezhaDash 的搜索按钮，打开前台命令面板
//
// Search button ported and adapted from NezhaDash opening the dashboard command palette

import { MagnifyingGlassIcon } from "@heroicons/react/20/solid";
import { useCommand } from "@/app/context/command-context";
import { useTranslations } from "@/lib/use-translations";
import { Button } from "./ui/button";

export function SearchButton() {
	const { openCommand } = useCommand();
	const t = useTranslations("Common");

	return (
		<Button
			variant="outline"
			size="sm"
			className="cursor-pointer rounded-full bg-white px-[9px] hover:bg-accent/50 dark:bg-black dark:hover:bg-accent/50"
			onClick={openCommand}
			title={t("search")}
		>
			<MagnifyingGlassIcon className="size-4" />
			<span className="sr-only">{t("search")}</span>
		</Button>
	);
}
