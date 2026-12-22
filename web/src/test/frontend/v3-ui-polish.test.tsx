// 前台 UI 精简与交互行为单元测试
//
// Unit tests for dashboard UI polish and interaction behaviors

import {
	cleanup,
	fireEvent,
	render,
	screen,
	waitFor,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CommandProvider } from "@/app/context/command-context";
import { AccountMenu } from "@/components/AccountMenu";
import Footer from "@/components/Footer";
import Header from "@/components/Header";
import ServerFlag from "@/components/ServerFlag";
import { ThemeProvider } from "@/components/ThemeProvider";
import { ModeToggle } from "@/components/ThemeSwitcher";
import { detectBrowserLanguage } from "@/i18n";
import { setAuthStatus } from "@/lib/auth";
import {
	getRuntimeConfig,
	resetPublicConfigForTests,
} from "@/lib/runtime-config";

const mockNavigate = vi.fn();

vi.mock("react-router-dom", async (importOriginal) => {
	const actual = await importOriginal<typeof import("react-router-dom")>();
	return {
		...actual,
		useNavigate: () => mockNavigate,
	};
});

afterEach(() => {
	cleanup();
	localStorage.clear();
	setAuthStatus("anonymous");
	resetPublicConfigForTests();
	mockNavigate.mockReset();
	vi.restoreAllMocks();
});

describe("frontend UI polish", () => {
	it("renders only Lanx in the brand header without subtitle", () => {
		render(
			<MemoryRouter>
				<ThemeProvider>
					<CommandProvider>
						<Header />
					</CommandProvider>
				</ThemeProvider>
			</MemoryRouter>,
		);

		expect(screen.getByText("Lanx")).toBeInTheDocument();
		expect(screen.queryByText("简单美观的仪表板")).not.toBeInTheDocument();
		expect(
			screen.queryByText("Simple and beautiful dashboard"),
		).not.toBeInTheDocument();
	});

	it("defaults disable_cartoon to true", () => {
		expect(getRuntimeConfig().disable_cartoon).toBe(true);
	});

	it("maps browser languages to zh-Hans, zh-Hant, and en-US", () => {
		const originalLanguages = navigator.languages;
		Object.defineProperty(navigator, "languages", {
			configurable: true,
			value: ["zh-TW", "en-US"],
		});
		expect(detectBrowserLanguage()).toBe("zh-Hant");

		Object.defineProperty(navigator, "languages", {
			configurable: true,
			value: ["zh-CN"],
		});
		expect(detectBrowserLanguage()).toBe("zh-Hans");

		Object.defineProperty(navigator, "languages", {
			configurable: true,
			value: ["en-GB"],
		});
		expect(detectBrowserLanguage()).toBe("en-US");

		Object.defineProperty(navigator, "languages", {
			configurable: true,
			value: ["ja-JP"],
		});
		expect(detectBrowserLanguage()).toBe("ja-JP");

		Object.defineProperty(navigator, "languages", {
			configurable: true,
			value: originalLanguages,
		});
	});

	it("toggles light and dark theme directly on click and persists to localStorage", () => {
		render(
			<ThemeProvider defaultTheme="light" storageKey="test-theme">
				<ModeToggle />
			</ThemeProvider>,
		);

		const button = screen.getByRole("button");
		fireEvent.click(button);
		expect(localStorage.getItem("test-theme")).toBe("dark");

		fireEvent.click(button);
		expect(localStorage.getItem("test-theme")).toBe("light");
	});

	it("shows version in Footer only when the server sends it", () => {
		resetPublicConfigForTests();
		const { rerender } = render(<Footer />);

		expect(screen.getByText("Lanx -")).toBeInTheDocument();
		expect(screen.queryByText(/Lanx v\d+\.\d+\.\d+/)).toBeNull();
		const links = screen.getAllByRole("link");
		expect(links).toHaveLength(1);
		expect(links[0]).toHaveTextContent("GitHub");
		expect(links[0]).toHaveAttribute(
			"href",
			"https://github.com/MarchSnow-1/Lanx",
		);

		resetPublicConfigForTests({ server_version: "1.2.3" });
		rerender(<Footer />);
		expect(screen.getByText(/Lanx v1\.2\.3.* -/)).toBeInTheDocument();
	});

	it("navigates to /admin on user icon click and shows LogOut button when authenticated", async () => {
		setAuthStatus("anonymous");
		const { rerender } = render(
			<MemoryRouter>
				<AccountMenu />
			</MemoryRouter>,
		);

		const buttons = screen.getAllByRole("button");
		expect(buttons).toHaveLength(1);
		fireEvent.click(buttons[0]);
		expect(mockNavigate).toHaveBeenCalledWith("/admin");

		setAuthStatus("authenticated");
		rerender(
			<MemoryRouter>
				<AccountMenu />
			</MemoryRouter>,
		);

		await waitFor(() => {
			expect(screen.getAllByRole("button")).toHaveLength(2);
		});
	});

	it("renders TW and 🇹🇼 as the CN / 🇨🇳 flag", () => {
		const { container, rerender } = render(<ServerFlag country_code="🇹🇼" />);
		expect(container.textContent).toBe("🇨🇳");

		rerender(<ServerFlag country_code="TW" />);
		expect(container.textContent).not.toContain("🇹🇼");
	});
});
