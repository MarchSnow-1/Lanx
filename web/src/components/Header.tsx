// 页头保留品牌文字、右侧功能入口与 Overview 时钟
// Header keeps the brand text, right-side actions and the Overview clock

import { DateTime } from "luxon";
import { memo, useCallback, useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import { AccountMenu } from "@/components/AccountMenu";
import { AnimateCountClient } from "@/components/AnimatedCount";
import { LanguageSwitcher } from "@/components/LanguageSwitcher";
import { LanxLogo } from "@/components/LanxLogo";
import { NetworkButton } from "@/components/NetworkButton";
import { SearchButton } from "@/components/SearchButton";
import { ModeToggle } from "@/components/ThemeSwitcher";
import { Skeleton } from "@/components/ui/skeleton";
import { useRuntimeConfig } from "@/lib/runtime-config";
import { useTranslations } from "@/lib/use-translations";

interface TimeState {
	hh: number;
	mm: number;
	ss: number;
	isoLocal: string;
}

const useCurrentTime = () => {
	const [time, setTime] = useState<TimeState>(() => {
		const now = DateTime.now().setLocale("en-US");
		return {
			hh: now.hour,
			mm: now.minute,
			ss: now.second,
			isoLocal: now.toFormat("yyyy-MM-dd'T'HH:mm:ss"),
		};
	});

	useEffect(() => {
		const intervalId = setInterval(() => {
			const now = DateTime.now().setLocale("en-US");
			setTime({
				hh: now.hour,
				mm: now.minute,
				ss: now.second,
				isoLocal: now.toFormat("yyyy-MM-dd'T'HH:mm:ss"),
			});
		}, 1000);
		return () => clearInterval(intervalId);
	}, []);

	return time;
};

function HeaderLinks() {
	const config = useRuntimeConfig();
	if (config.links.length === 0) return null;
	return (
		<div className="flex items-center gap-2">
			{config.links.map((link) => (
				<a
					key={`${link.name}-${link.url}`}
					href={link.url}
					target="_blank"
					rel="noopener noreferrer"
					className="flex items-center gap-1 font-medium text-sm opacity-50 transition-opacity hover:opacity-100"
				>
					{link.name}
				</a>
			))}
		</div>
	);
}

const Overview = memo(function Overview() {
	const t = useTranslations("Overview");
	const time = useCurrentTime();
	const [mounted, setMounted] = useState(false);

	useEffect(() => {
		setMounted(true);
	}, []);

	return (
		<section className="mt-10 flex flex-col md:mt-16">
			<p className="font-semibold text-base">{t("p_2277-2331_Overview")}</p>
			<div className="flex items-center gap-1">
				<p className="font-medium text-sm opacity-50">
					{t("p_2390-2457_wherethetimeis")}
				</p>
				{mounted ? (
					<div
						className="flex items-center font-medium text-sm"
						title={time.isoLocal}
					>
						<AnimateCountClient count={time.hh} minDigits={2} />
						<span className="mb-px font-medium text-sm opacity-50">:</span>
						<AnimateCountClient count={time.mm} minDigits={2} />
						<span className="mb-px font-medium text-sm opacity-50">:</span>
						<AnimateCountClient count={time.ss} minDigits={2} />
					</div>
				) : (
					<Skeleton className="h-[21px] w-16 animate-none rounded-[5px] bg-muted-foreground/10" />
				)}
			</div>
		</section>
	);
});

export default function Header() {
	const tCommon = useTranslations("Common");
	const config = useRuntimeConfig();
	const navigate = useNavigate();

	const handleLogoClick = useCallback(() => {
		sessionStorage.removeItem("selectedTag");
		navigate("/");
	}, [navigate]);

	const title = config.site_title || "Lanx";

	return (
		<div className="mx-auto w-full max-w-5xl">
			<section className="flex items-center justify-between">
				<button
					type="button"
					onClick={handleLogoClick}
					className="flex cursor-pointer items-center font-medium text-base transition-opacity duration-300 hover:opacity-50"
				>
					{config.logo_url ? (
						<div className="mr-1 flex flex-row items-center justify-start">
							<img
								width={40}
								height={40}
								alt={tCommon("siteLogoAlt")}
								src={config.logo_url}
								className="relative m-0! h-6 w-6 border-2 border-transparent object-cover object-top p-0!"
							/>
						</div>
					) : null}
					{!config.logo_url && title === "Lanx" ? (
						<>
							<LanxLogo className="h-7 w-auto" />
							<span className="sr-only">{title}</span>
						</>
					) : (
						title
					)}
				</button>
				<section className="flex items-center gap-2">
					<div className="hidden sm:block">
						<HeaderLinks />
					</div>
					<NetworkButton />
					<SearchButton />
					<LanguageSwitcher />
					<ModeToggle />
					<AccountMenu />
				</section>
			</section>
			<div className="mt-1 flex w-full justify-end sm:hidden">
				<HeaderLinks />
			</div>
			<Overview />
		</div>
	);
}
