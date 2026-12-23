import { useState } from "react";
import { AppShell } from "./components/layout/AppShell";
import { HomeDashboard } from "./components/dashboard/HomeDashboard";
import { ProjectDashboard } from "./components/dashboard/ProjectDashboard";
import { DiaryDashboard } from "./components/personal/DiaryDashboard";
import { SettingsView } from "./components/settings/SettingsView";
import { DeepResearchView } from "./components/research/DeepResearchView";
import { Welcome } from "./components/onboarding/Welcome";
import { HardwareCheck } from "./components/onboarding/HardwareCheck";
import { ModelPicker } from "./components/onboarding/ModelPicker";
import { PersonalFolderPicker } from "./components/onboarding/PersonalFolderPicker";
import { useProjectStore, selectActiveProject } from "./state/projectStore";
import { useNavStore } from "./state/navStore";
import { useSettingsStore } from "./state/settingsStore";

export default function App() {
  const view = useNavStore((state) => state.view);
  const project = useProjectStore(selectActiveProject);
  const onboardingComplete = useSettingsStore((state) => state.onboardingComplete);
  const completeOnboarding = useSettingsStore((state) => state.completeOnboarding);
  const showSettings = useNavStore((state) => state.showSettings);
  const [onboardingStep, setOnboardingStep] = useState(0);
  const [pendingApiSetup, setPendingApiSetup] = useState(false);

  if (!onboardingComplete) {
    return (
      <div style={{ height: "100%", display: "flex", alignItems: "safe center", justifyContent: "center", padding: 24, background: "var(--app-bg)", overflowY: "auto" }}>
        {onboardingStep === 0 && (
          <Welcome onNext={() => setOnboardingStep(1)} onSkip={completeOnboarding} />
        )}
        {onboardingStep === 1 && (
          <HardwareCheck onNext={() => setOnboardingStep(2)} onBack={() => setOnboardingStep(0)} />
        )}
        {onboardingStep === 2 && (
          <ModelPicker
            onNext={() => setOnboardingStep(3)}
            onBack={() => setOnboardingStep(1)}
            onUseApi={() => {
              setPendingApiSetup(true);
              setOnboardingStep(3);
            }}
          />
        )}
        {onboardingStep === 3 && (
          <PersonalFolderPicker
            onFinish={() => {
              completeOnboarding();
              if (pendingApiSetup) showSettings("model-runtime");
            }}
            onBack={() => setOnboardingStep(2)}
          />
        )}
      </div>
    );
  }

  return (
    <AppShell>
      {view === "settings" ? (
        <SettingsView />
      ) : view === "deep-research" ? (
        <DeepResearchView />
      ) : view === "diary" ? (
        <DiaryDashboard />
      ) : project ? (
        <ProjectDashboard key={project.id} project={project} />
      ) : (
        <HomeDashboard />
      )}
    </AppShell>
  );
}
