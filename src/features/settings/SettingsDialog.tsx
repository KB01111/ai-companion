import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  closeSettings,
  openSettings,
  useSettingsDialog,
  type SettingsDialogState,
} from "@/features/window-controls/window-state";

import { AboutSettings } from "./AboutSettings";
import { GeneralSettings } from "./GeneralSettings";
import { GraphicsSettings } from "./GraphicsSettings";
import { ProviderSettings } from "./ProviderSettings";
import { SandboxSettings } from "./SandboxSettings";

export function SettingsDialog() {
  const { open, section } = useSettingsDialog();
  return (
    <Dialog open={open} onOpenChange={(next) => (next ? openSettings(section) : closeSettings())}>
      <DialogContent className="flex max-h-[calc(100%-2rem)] w-[calc(100%-1.5rem)] max-w-xl flex-col gap-3 p-4 sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>Settings</DialogTitle>
          <DialogDescription className="sr-only">Configure AI Companion</DialogDescription>
        </DialogHeader>
        <Tabs
          value={section}
          onValueChange={(v) => openSettings(v as SettingsDialogState["section"])}
          className="flex min-h-0 flex-1 flex-col"
        >
          <TabsList className="grid w-full grid-cols-5">
            <TabsTrigger value="general">General</TabsTrigger>
            <TabsTrigger value="providers">Providers</TabsTrigger>
            <TabsTrigger value="commands">Commands</TabsTrigger>
            <TabsTrigger value="graphics">Graphics</TabsTrigger>
            <TabsTrigger value="about">About</TabsTrigger>
          </TabsList>
          <ScrollArea className="mt-2 min-h-0 flex-1 pr-3">
            <TabsContent value="general">
              <GeneralSettings />
            </TabsContent>
            <TabsContent value="providers">
              <ProviderSettings />
            </TabsContent>
            <TabsContent value="commands">
              <SandboxSettings />
            </TabsContent>
            <TabsContent value="graphics">
              <GraphicsSettings />
            </TabsContent>
            <TabsContent value="about">
              <AboutSettings />
            </TabsContent>
          </ScrollArea>
        </Tabs>
      </DialogContent>
    </Dialog>
  );
}
