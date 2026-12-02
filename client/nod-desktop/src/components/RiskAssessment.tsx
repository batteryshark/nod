import { ChevronDown } from "lucide-react";
import type { RiskAdvice } from "../types";

export function RiskAssessment({ advice }: { advice: RiskAdvice }) {
  return (
    <details className={`riskAdvice ${advice.level}`} open>
      <summary>
        <strong className="riskLevel">
          <svg aria-hidden="true" viewBox="0 0 20 16" width="20" height="16">
            <rect x="1" y="10" width="4" height="5" />
            <rect x="8" y="6" width="4" height="9" />
            <rect x="15" y="1" width="4" height="14" />
          </svg>
          {advice.level[0].toUpperCase() + advice.level.slice(1)} risk
        </strong>
        <span>Why this level?</span>
        <ChevronDown size={16} aria-hidden="true" />
      </summary>
      <dl>
        <dt>Requested scope</dt>
        <dd>{advice.reason}</dd>
        {advice.history && <>
          <dt>Related earlier request</dt>
          <dd>{advice.history}</dd>
        </>}
        {advice.context && <>
          <dt>Operator note for this issuer</dt>
          <dd>{advice.context}</dd>
        </>}
      </dl>
    </details>
  );
}
