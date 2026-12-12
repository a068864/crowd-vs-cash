from tools.skill_opt.envs.common import CvcSplitDataLoader


class CvcExpectationsDataLoader(CvcSplitDataLoader):
    def __init__(self, **kwargs) -> None:
        super().__init__(benchmark_name="cvc_expectations", **kwargs)
