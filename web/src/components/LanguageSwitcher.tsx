// Lanx 前台语言切换器，复用三语资源并提供无障碍标签
//
// Lanx dashboard language switcher reusing three locale resources with accessible labels

import { CheckCircleIcon, LanguageIcon } from "@heroicons/react/20/solid";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { safeLocalStorage } from "@/lib/storage";
import { LANGUAGE_ITEMS } from "@/lib/use-translations";
import { cn } from "@/lib/utils";

export function LanguageSwitcher() {
	const { i18n, t } = useTranslation();
	const locale = i18n.resolvedLanguage ?? i18n.language;

	return (
		<DropdownMenu>
			<DropdownMenuTrigger asChild>
				<Button
					variant="outline"
					size="sm"
					className="cursor-pointer rounded-full bg-white px-[9px] hover:bg-accent/50 dark:bg-black dark:hover:bg-accent/50"
					title={t("Common.changeLanguage")}
				>
					<LanguageIcon className="size-4" />
					<span className="sr-only">{t("Common.changeLanguage")}</span>
				</Button>
			</DropdownMenuTrigger>
			<DropdownMenuContent
				className="flex flex-col gap-0.5 border-none shadow-md shadow-stone-200/50 ring ring-stone-200 dark:shadow-none dark:ring-stone-800"
				align="end"
			>
				{LANGUAGE_ITEMS.map((item, index) => (
					<DropdownMenuItem
						key={item.code}
						onSelect={() => {
							safeLocalStorage.setItem("language", item.code);
							void i18n.changeLanguage(item.code);
						}}
						className={cn(
							{
								"gap-3 bg-muted font-semibold": locale === item.code,
							},
							{
								"rounded-t-[5px]": index === LANGUAGE_ITEMS.length - 1,
								"rounded-[5px]":
									index !== 0 && index !== LANGUAGE_ITEMS.length - 1,
								"rounded-b-[5px]": index === 0,
							},
						)}
					>
						{item.name}{" "}
						{locale === item.code && <CheckCircleIcon className="size-4" />}
					</DropdownMenuItem>
				))}
			</DropdownMenuContent>
		</DropdownMenu>
	);
}
