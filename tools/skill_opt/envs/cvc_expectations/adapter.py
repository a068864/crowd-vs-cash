from tools.skill_opt.envs.common import CvcBaseAdapter


class CvcExpectationsAdapter(CvcBaseAdapter):
    benchmark_name = "cvc_expectations"
    skill_name = "expectations-audit"
    seed_skill_relpath = "tools/skill_opt/envs/cvc_expectations/skills/seed_SKILL.md"
