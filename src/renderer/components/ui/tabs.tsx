"use client";

import { Tabs as TabsPrimitive } from "@base-ui/react/tabs";
import * as React from "react";
import { useSlidingIndicator } from "@/lib/motion";
import { cn } from "@/lib/utils";

export type TabsVariant = "default" | "underline";

const TabsActiveContext = React.createContext<unknown>(undefined);

export function Tabs({
  className,
  value,
  defaultValue,
  onValueChange,
  ...props
}: TabsPrimitive.Root.Props): React.ReactElement {
  const [uncontrolled, setUncontrolled] = React.useState(defaultValue);
  const activeValue = value !== undefined ? value : uncontrolled;
  return (
    <TabsActiveContext.Provider value={activeValue}>
      <TabsPrimitive.Root
        className={cn(
          "flex flex-col gap-2 data-[orientation=vertical]:flex-row",
          className,
        )}
        data-slot="tabs"
        value={value}
        defaultValue={defaultValue}
        onValueChange={(next, details) => {
          if (value === undefined) setUncontrolled(next);
          onValueChange?.(next, details);
        }}
        {...props}
      />
    </TabsActiveContext.Provider>
  );
}

export function TabsList({
  variant = "default",
  className,
  children,
  ...props
}: TabsPrimitive.List.Props & {
  variant?: TabsVariant;
}): React.ReactElement {
  const activeValue = React.useContext(TabsActiveContext);
  const listRef = React.useRef<HTMLDivElement>(null);
  const pillRef = React.useRef<HTMLSpanElement>(null);
  const [domTick, setDomTick] = React.useState(0);

  React.useEffect(() => {
    const el = listRef.current;
    if (!el || typeof MutationObserver === "undefined") return;
    const mo = new MutationObserver(() => setDomTick(tick => tick + 1));
    mo.observe(el, { subtree: true, attributes: true, attributeFilter: ["data-active"], childList: true });
    return () => mo.disconnect();
  }, []);

  const activeKey = typeof activeValue === "string" || typeof activeValue === "number"
    ? activeValue
    : domTick;

  useSlidingIndicator(listRef, pillRef, '[data-slot="tabs-tab"][data-active]', activeKey, {
    axis: "x",
    deps: [domTick],
  });

  return (
    <TabsPrimitive.List
      ref={listRef}
      className={cn(
        "relative z-0 flex w-fit items-center justify-center gap-x-0.5 text-muted-foreground",
        "data-[orientation=vertical]:flex-col",
        variant === "default"
          ? "rounded-lg bg-muted p-0.5 text-muted-foreground"
          : "data-[orientation=vertical]:px-1 data-[orientation=horizontal]:py-1 *:data-[slot=tabs-tab]:hover:bg-accent",
        className,
      )}
      data-slot="tabs-list"
      {...props}
    >
      <span ref={pillRef} className="sliding-pill" aria-hidden="true" />
      {children}
    </TabsPrimitive.List>
  );
}

function extractPlainTabLabel(children: React.ReactNode): string | undefined {
  if (typeof children === "string") return children.trim() || undefined;
  if (React.isValidElement<{ children?: React.ReactNode }>(children) && children.type === "span") {
    return typeof children.props.children === "string" ? children.props.children.trim() || undefined : undefined;
  }
  return undefined;
}

export function TabsTab({
  className,
  children,
  ...props
}: TabsPrimitive.Tab.Props): React.ReactElement {
  const reserveLabel = extractPlainTabLabel(children);
  return (
    <TabsPrimitive.Tab
      className={cn(
        "relative flex h-9 shrink-0 grow cursor-pointer items-center justify-center gap-1.5 whitespace-nowrap rounded-md border border-transparent px-[calc(--spacing(2.5)-1px)] font-medium text-base outline-none transition-[color,background-color,box-shadow] hover:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring data-disabled:pointer-events-none data-[orientation=vertical]:w-full data-[orientation=vertical]:justify-start data-active:text-foreground data-disabled:opacity-64 sm:h-8 sm:text-sm [&_svg:not([class*='size-'])]:size-4.5 sm:[&_svg:not([class*='size-'])]:size-4 [&_svg]:pointer-events-none [&_svg]:-mx-0.5 [&_svg]:shrink-0",
        className,
      )}
      data-slot="tabs-tab"
      data-label={reserveLabel}
      {...props}
    >
      {children}
    </TabsPrimitive.Tab>
  );
}

export function TabsPanel({
  className,
  ...props
}: TabsPrimitive.Panel.Props): React.ReactElement {
  return (
    <TabsPrimitive.Panel
      className={cn("flex-1 outline-none", className)}
      data-slot="tabs-content"
      {...props}
    />
  );
}

export { TabsPrimitive, TabsTab as TabsTrigger, TabsPanel as TabsContent };
