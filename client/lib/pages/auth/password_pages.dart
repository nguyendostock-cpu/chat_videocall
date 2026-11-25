import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class ForgotPasswordPage extends ConsumerStatefulWidget {
  const ForgotPasswordPage({super.key});

  @override
  ConsumerState<ForgotPasswordPage> createState() => _ForgotPasswordPageState();
}

class _ForgotPasswordPageState extends ConsumerState<ForgotPasswordPage> {
  final _formKey = GlobalKey<FormState>();
  final _emailController = TextEditingController();

  @override
  void dispose() {
    _emailController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!(_formKey.currentState?.validate() ?? false)) return;
    await ref.read(authControllerProvider.notifier).forgotPassword(_emailController.text);
  }

  @override
  Widget build(BuildContext context) {
    final isLoading = ref.watch(authControllerProvider.select((s) => s.isLoading));
    final infoMessage = ref.watch(authControllerProvider.select((s) => s.infoMessage));
    final errorMessage = ref.watch(authControllerProvider.select((s) => s.errorMessage));

    return _PasswordFormScaffold(
      title: 'Quên mật khẩu',
      formKey: _formKey,
      infoMessage: infoMessage,
      errorMessage: errorMessage,
      children: <Widget>[
        TextFormField(
          controller: _emailController,
          keyboardType: TextInputType.emailAddress,
          decoration: const InputDecoration(
            labelText: 'Email đã đăng ký',
            prefixIcon: Icon(Icons.email_outlined),
          ),
          textInputAction: TextInputAction.done,
          onFieldSubmitted: (_) => _submit(),
          validator: (value) =>
              (value == null || !value.contains('@')) ? 'Vui lòng nhập email hợp lệ.' : null,
        ),
        const SizedBox(height: AppSpacing.lg),
        FilledButton(
          onPressed: isLoading ? null : _submit,
          child: isLoading
              ? const AdaptiveLoadingIndicator(size: 18)
              : const Text('Gửi yêu cầu đặt lại'),
        ),
        const SizedBox(height: AppSpacing.sm),
        TextButton(
          onPressed: () => context.push(AppRoutes.resetPassword),
          child: const Text('Đã có mã đặt lại? Nhập mã ngay'),
        ),
      ],
    );
  }
}

class ResetPasswordPage extends ConsumerStatefulWidget {
  const ResetPasswordPage({super.key});

  @override
  ConsumerState<ResetPasswordPage> createState() => _ResetPasswordPageState();
}

class _ResetPasswordPageState extends ConsumerState<ResetPasswordPage> {
  final _formKey = GlobalKey<FormState>();
  final _tokenController = TextEditingController();
  final _newPasswordController = TextEditingController();
  bool _obscurePassword = true;

  @override
  void dispose() {
    _tokenController.dispose();
    _newPasswordController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!(_formKey.currentState?.validate() ?? false)) return;
    final ok = await ref.read(authControllerProvider.notifier).resetPassword(
          resetToken: _tokenController.text,
          newPassword: _newPasswordController.text,
        );
    if (!mounted || !ok) return;
    context.go(AppRoutes.login);
  }

  @override
  Widget build(BuildContext context) {
    final isLoading = ref.watch(authControllerProvider.select((s) => s.isLoading));
    final errorMessage = ref.watch(authControllerProvider.select((s) => s.errorMessage));

    return _PasswordFormScaffold(
      title: 'Đặt lại mật khẩu',
      formKey: _formKey,
      errorMessage: errorMessage,
      children: <Widget>[
        TextFormField(
          controller: _tokenController,
          decoration: const InputDecoration(
            labelText: 'Mã đặt lại (Email hoặc Admin CLI)',
            prefixIcon: Icon(Icons.key_outlined),
          ),
          textInputAction: TextInputAction.next,
          validator: (value) =>
              (value == null || value.trim().isEmpty) ? 'Vui lòng nhập mã đặt lại.' : null,
        ),
        const SizedBox(height: AppSpacing.md),
        TextFormField(
          controller: _newPasswordController,
          obscureText: _obscurePassword,
          decoration: _passwordDecoration(
            label: 'Mật khẩu mới (tối thiểu 10 ký tự)',
            icon: Icons.lock_outline,
            obscure: _obscurePassword,
            onToggle: () => setState(() => _obscurePassword = !_obscurePassword),
          ),
          textInputAction: TextInputAction.done,
          onFieldSubmitted: (_) => _submit(),
          validator: (value) =>
              (value == null || value.length < 10) ? 'Mật khẩu phải từ 10 ký tự trở lên.' : null,
        ),
        const SizedBox(height: AppSpacing.lg),
        FilledButton(
          onPressed: isLoading ? null : _submit,
          child: isLoading
              ? const AdaptiveLoadingIndicator(size: 18)
              : const Text('Xác nhận đặt lại mật khẩu'),
        ),
      ],
    );
  }
}

class ChangePasswordPage extends ConsumerStatefulWidget {
  const ChangePasswordPage({super.key});

  @override
  ConsumerState<ChangePasswordPage> createState() => _ChangePasswordPageState();
}

class _ChangePasswordPageState extends ConsumerState<ChangePasswordPage> {
  final _formKey = GlobalKey<FormState>();
  final _currentPasswordController = TextEditingController();
  final _newPasswordController = TextEditingController();
  bool _obscureCurrentPassword = true;
  bool _obscureNewPassword = true;

  @override
  void dispose() {
    _currentPasswordController.dispose();
    _newPasswordController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!(_formKey.currentState?.validate() ?? false)) return;
    final ok = await ref.read(authControllerProvider.notifier).changePassword(
          currentPassword: _currentPasswordController.text,
          newPassword: _newPasswordController.text,
        );
    if (!mounted || !ok) return;
    _currentPasswordController.clear();
    _newPasswordController.clear();
  }

  @override
  Widget build(BuildContext context) {
    final isLoading = ref.watch(authControllerProvider.select((s) => s.isLoading));
    final infoMessage = ref.watch(authControllerProvider.select((s) => s.infoMessage));
    final errorMessage = ref.watch(authControllerProvider.select((s) => s.errorMessage));

    return _PasswordFormScaffold(
      title: 'Đổi mật khẩu',
      formKey: _formKey,
      infoMessage: infoMessage,
      errorMessage: errorMessage,
      children: <Widget>[
        TextFormField(
          controller: _currentPasswordController,
          obscureText: _obscureCurrentPassword,
          decoration: _passwordDecoration(
            label: 'Mật khẩu hiện tại',
            icon: Icons.lock_outline,
            obscure: _obscureCurrentPassword,
            onToggle: () => setState(() => _obscureCurrentPassword = !_obscureCurrentPassword),
          ),
          textInputAction: TextInputAction.next,
          validator: (value) =>
              (value == null || value.isEmpty) ? 'Vui lòng nhập mật khẩu hiện tại.' : null,
        ),
        const SizedBox(height: AppSpacing.md),
        TextFormField(
          controller: _newPasswordController,
          obscureText: _obscureNewPassword,
          decoration: _passwordDecoration(
            label: 'Mật khẩu mới (tối thiểu 10 ký tự)',
            icon: Icons.lock_reset,
            obscure: _obscureNewPassword,
            onToggle: () => setState(() => _obscureNewPassword = !_obscureNewPassword),
          ),
          textInputAction: TextInputAction.done,
          onFieldSubmitted: (_) => _submit(),
          validator: (value) => (value == null || value.length < 10)
              ? 'Mật khẩu mới phải từ 10 ký tự trở lên.'
              : null,
        ),
        const SizedBox(height: AppSpacing.lg),
        FilledButton(
          onPressed: isLoading ? null : _submit,
          child: isLoading
              ? const AdaptiveLoadingIndicator(size: 18)
              : const Text('Cập nhật mật khẩu'),
        ),
      ],
    );
  }
}

InputDecoration _passwordDecoration({
  required String label,
  required IconData icon,
  required bool obscure,
  required VoidCallback onToggle,
}) {
  return InputDecoration(
    labelText: label,
    prefixIcon: Icon(icon),
    suffixIcon: IconButton(
      tooltip: obscure ? 'Hiện mật khẩu' : 'Ẩn mật khẩu',
      onPressed: onToggle,
      icon: Icon(obscure ? Icons.visibility : Icons.visibility_off),
    ),
  );
}

class _PasswordFormScaffold extends StatelessWidget {
  const _PasswordFormScaffold({
    required this.title,
    required this.formKey,
    required this.children,
    this.infoMessage,
    this.errorMessage,
  });

  final String title;
  final GlobalKey<FormState> formKey;
  final List<Widget> children;
  final String? infoMessage;
  final String? errorMessage;

  Widget _buildNotice(
    BuildContext context, {
    required String message,
    required Color bg,
    required Color fg,
    required IconData icon,
  }) {
    return DecoratedBox(
      decoration: BoxDecoration(color: bg, borderRadius: BorderRadius.circular(AppRadii.sm)),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: AppSpacing.sm),
        child: Row(
          children: <Widget>[
            Icon(icon, size: 18, color: fg),
            const SizedBox(width: AppSpacing.sm),
            Expanded(
              child: Text(
                message,
                style: Theme.of(context).textTheme.bodySmall?.copyWith(color: fg),
              ),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;

    return Scaffold(
      appBar: AppBar(title: Text(title)),
      body: AdaptiveScrollbar(
        builder: (context, scrollController) => Center(
          child: SingleChildScrollView(
            controller: scrollController,
            physics: AppBreakpoints.scrollPhysicsFor(context),
            padding: const EdgeInsets.all(AppSpacing.xxl),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 420),
              child: Card(
                child: Padding(
                  padding: const EdgeInsets.all(AppSpacing.xxl),
                  child: Form(
                    key: formKey,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Center(
                          child: CircleAvatar(
                            radius: 26,
                            backgroundColor: colors.primaryContainer,
                            foregroundColor: colors.onPrimaryContainer,
                            child: const Icon(Icons.forum_rounded, size: 28),
                          ),
                        ),
                        const SizedBox(height: AppSpacing.md),
                        Text(title, style: textTheme.headlineSmall, textAlign: TextAlign.center),
                        const SizedBox(height: AppSpacing.lg),
                        if (infoMessage != null) ...<Widget>[
                          _buildNotice(
                            context,
                            message: infoMessage!,
                            bg: colors.primaryContainer,
                            fg: colors.onPrimaryContainer,
                            icon: Icons.check_circle_outline,
                          ),
                          const SizedBox(height: AppSpacing.md),
                        ],
                        if (errorMessage != null) ...<Widget>[
                          _buildNotice(
                            context,
                            message: errorMessage!,
                            bg: colors.errorContainer,
                            fg: colors.onErrorContainer,
                            icon: Icons.error_outline,
                          ),
                          const SizedBox(height: AppSpacing.md),
                        ],
                        ...children,
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
